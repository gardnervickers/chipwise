//! Incremental clearing on an affine chart lattice. A periodic axis changes
//! addressing and displacement, while the cutter and search use the same code.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use crate::motion_time::{CUT_FEED, lift_seconds, link_seconds};
use crate::problem::{
    ChartProblem, CutPhase, CutRun, CuttingSense, Domain, EntryEvent, EntryKind, Kind, Metric,
    Move, Path, Point, Region,
};

const ARC_SAMPLES: usize = 48;

struct Grid {
    origin: Point,
    spacing: Point,
    size: [i32; 2],
    periodic: bool,
    // The zero contour approximates the stock boundary. Positive values are
    // material and negative values represent clearance into the swept area.
    signed: Vec<f32>,
    // A lower bound on the exact swept-area margin at each lattice node.
    cleared: Vec<f32>,
}

impl Grid {
    fn new(problem: &ChartProblem, h: f64) -> Result<Self, String> {
        let [lo, hi] = problem.bounds();
        let mut origin = [lo[0] - h, lo[1] - h];
        let mut size = [
            ((hi[0] - lo[0]) / h).ceil() as i32 + 3,
            ((hi[1] - lo[1]) / h).ceil() as i32 + 3,
        ];
        let mut spacing = [h, h];
        let periodic = if let Domain::Periodic { period } = problem.domain {
            origin[1] = problem.chart_origin;
            size[1] = (period / h).ceil() as i32;
            spacing[1] = period / f64::from(size[1]);
            true
        } else {
            false
        };
        let length = (size[0] as usize)
            .checked_mul(size[1] as usize)
            .filter(|&length| length <= 20_000_000)
            .ok_or("planner grid exceeds 20 million samples")?;
        let mut grid = Self {
            origin,
            size,
            spacing,
            periodic,
            signed: vec![-(h as f32); length],
            cleared: vec![0.; length],
        };
        grid.load_material(problem.domain, &problem.initial_material);
        Ok(grid)
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        if x < 0 || x >= self.size[0] {
            return None;
        }
        let y = if self.periodic {
            y.rem_euclid(self.size[1])
        } else if y < 0 || y >= self.size[1] {
            return None;
        } else {
            y
        };
        Some((y * self.size[0] + x) as usize)
    }

    fn node(&self, x: i32, y: i32) -> Point {
        [
            self.origin[0] + f64::from(x) * self.spacing[0],
            self.origin[1] + f64::from(y) * self.spacing[1],
        ]
    }

    fn grid_coords(&self, q: Point) -> Point {
        [
            (q[0] - self.origin[0]) / self.spacing[0],
            (q[1] - self.origin[1]) / self.spacing[1],
        ]
    }

    fn value(&self, x: i32, y: i32) -> f64 {
        self.index(x, y)
            .map_or(-self.spacing[0], |i| f64::from(self.signed[i]))
    }

    fn sample(&self, q: Point) -> f64 {
        let [x, y] = self.grid_coords(q);
        let i = x.floor() as i32;
        let j = y.floor() as i32;
        let u = x - f64::from(i);
        let v = y - f64::from(j);
        let a = self.value(i, j) * (1.0 - u) + self.value(i + 1, j) * u;
        let b = self.value(i, j + 1) * (1.0 - u) + self.value(i + 1, j + 1) * u;
        a * (1.0 - v) + b * v
    }

    fn load_material(&mut self, domain: Domain, region: &Region) {
        let mut cross = Vec::new();
        for y in 0..self.size[1] {
            let level = self.node(0, y)[1];
            for &[left, right] in &region.bands {
                self.paint(y, left, right);
            }
            for poly in &region.polygons {
                let min = poly
                    .outer
                    .iter()
                    .map(|q| q[1])
                    .fold(f64::INFINITY, f64::min);
                let max = poly
                    .outer
                    .iter()
                    .map(|q| q[1])
                    .fold(f64::NEG_INFINITY, f64::max);
                let (first, last, period) = match domain {
                    Domain::Plane => (0, 0, 0.0),
                    Domain::Periodic { period } => (
                        ((min - level) / period).ceil() as i32,
                        ((max - level) / period).floor() as i32,
                        period,
                    ),
                };
                for copy in first..=last {
                    let scan = level + f64::from(copy) * period;
                    cross.clear();
                    for line in std::iter::once(&poly.outer).chain(&poly.holes) {
                        let edges = line.iter().zip(line.iter().cycle().skip(1));
                        for (a, b) in edges {
                            if (a[1] > scan) != (b[1] > scan) {
                                cross.push(a[0] + (scan - a[1]) * (b[0] - a[0]) / (b[1] - a[1]));
                            }
                        }
                    }
                    cross.sort_by(f64::total_cmp);
                    for pair in cross.chunks_exact(2) {
                        self.paint(y, pair[0], pair[1]);
                    }
                }
            }
        }
    }

    fn paint(&mut self, y: i32, left: f64, right: f64) {
        let h = self.spacing[0];
        let first = ((left - self.origin[0]) / h).ceil().max(0.0) as i32;
        let last = ((right - self.origin[0]) / h)
            .floor()
            .min(f64::from(self.size[0] - 1)) as i32;
        for x in first..=last {
            let i = (y * self.size[0] + x) as usize;
            let position = self.origin[0] + f64::from(x) * h;
            let distance = (position - left).min(right - position).clamp(0.0, h);
            self.signed[i] = self.signed[i].max(distance as f32);
        }
    }

    fn capsule_nodes(&self, a: Point, b: Point, scale: Point, radius: f64) -> ([i32; 2], [i32; 2]) {
        let min = self.grid_coords([
            a[0].min(b[0]) - radius / scale[0],
            a[1].min(b[1]) - radius / scale[1],
        ]);
        let max = self.grid_coords([
            a[0].max(b[0]) + radius / scale[0],
            a[1].max(b[1]) + radius / scale[1],
        ]);
        (
            [min[0].ceil().max(0.0) as i32, min[1].ceil() as i32],
            [
                max[0].floor().min(f64::from(self.size[0] - 1)) as i32,
                max[1].floor() as i32,
            ],
        )
    }

    fn stamp(&mut self, a: Point, b: Point, scale: Point, radius: f64) -> usize {
        let padding = self.spacing[0] * scale[0].max(scale[1]);
        let (lo, hi) = self.capsule_nodes(a, b, scale, radius + padding);
        let capsule = Capsule::new(a, b, scale);
        if lo[0] > hi[0] {
            return 0;
        }
        let mut removed = 0;
        let bound = self.spacing[0] as f32;
        let scale_max = scale[0].max(scale[1]);
        for y in lo[1]..=hi[1] {
            let Some(start) = self.index(lo[0], y) else {
                continue;
            };
            let end = start + (hi[0] - lo[0] + 1) as usize;
            for (offset, (value, swept)) in self.signed[start..end]
                .iter_mut()
                .zip(&mut self.cleared[start..end])
                .enumerate()
            {
                if *swept >= bound {
                    continue;
                }
                let x = self.origin[0] + f64::from(lo[0] + offset as i32) * self.spacing[0];
                let y = self.origin[1] + f64::from(y) * self.spacing[1];
                let signed =
                    ((capsule.distance_squared([x, y]).sqrt() - radius) / scale_max) as f32;
                *swept = swept.max((-signed).min(bound));
                if signed < *value {
                    removed += usize::from(signed <= 0.0 && *value > 0.0);
                    *value = signed.max(-bound);
                }
            }
        }
        removed
    }

    fn swept_capsule(&self, a: Point, b: Point, scale: Point, radius: f64) -> bool {
        let half_cell = 0.5 * self.spacing[0].hypot(self.spacing[1]) + 1e-7;
        let padded = radius + half_cell * scale[0].max(scale[1]);
        let (lo, hi) = self.capsule_nodes(a, b, scale, padded);
        let capsule = Capsule::new(a, b, scale);
        for y in lo[1]..=hi[1] {
            for x in lo[0]..=hi[0] {
                let Some(i) = self.index(x, y) else {
                    return false;
                };
                if f64::from(self.cleared[i]) < half_cell
                    && capsule.distance_squared(self.node(x, y)) <= padded * padded
                {
                    return false;
                }
            }
        }
        true
    }

    // Recovery only needs binary occupancy. Intersect each row with the
    // endpoint disks and the tangent rectangle of the physical capsule,
    // rather than touching every node again to update a signed field.
    fn clear_rows(&mut self, a: Point, b: Point, scale: Point, radius: f64) {
        let axis = [(b[0] - a[0]) * scale[0], (b[1] - a[1]) * scale[1]];
        let length = norm(axis);
        let offset = if length > 0. {
            [-radius * axis[1] / length, radius * axis[0] / length]
        } else {
            [0., 0.]
        };
        let right = [
            offset,
            [axis[0] + offset[0], axis[1] + offset[1]],
            [axis[0] - offset[0], axis[1] - offset[1]],
            [-offset[0], -offset[1]],
        ];
        let (lo, hi) = self.capsule_nodes(a, b, scale, radius);
        for y in lo[1]..=hi[1] {
            let sy = (self.node(0, y)[1] - a[1]) * scale[1];
            let (mut left, mut rightward) = (f64::INFINITY, f64::NEG_INFINITY);
            for [x, y] in [[0., 0.], axis] {
                let dx2 = radius * radius - (sy - y) * (sy - y);
                if dx2 >= 0. {
                    let d = dx2.sqrt();
                    left = left.min(x - d);
                    rightward = rightward.max(x + d);
                }
            }
            for k in 0..4 {
                let [x, y] = right[k];
                let [x2, y2] = right[(k + 1) % 4];
                if (y <= sy && sy < y2) || (y2 <= sy && sy < y) {
                    let hit = x + (sy - y) * (x2 - x) / (y2 - y);
                    left = left.min(hit);
                    rightward = rightward.max(hit);
                }
            }
            if !left.is_finite() {
                continue;
            }
            let i = (((a[0] + left / scale[0] - self.origin[0]) / self.spacing[0]).ceil() as i32)
                .max(0);
            let j = (((a[0] + rightward / scale[0] - self.origin[0]) / self.spacing[0]).floor()
                as i32)
                .min(self.size[0] - 1);
            if i <= j
                && let Some(index) = self.index(i, y)
            {
                self.signed[index..index + (j - i + 1) as usize].fill(0.);
            }
        }
    }
}

struct Capsule {
    origin: Point,
    axis: Point,
    scale: Point,
    inverse_len_squared: f64,
}

impl Capsule {
    fn new(a: Point, b: Point, scale: Point) -> Self {
        let axis = [(b[0] - a[0]) * scale[0], (b[1] - a[1]) * scale[1]];
        let len_squared = axis[0] * axis[0] + axis[1] * axis[1];
        let inverse_len_squared = if len_squared > 0.0 {
            1.0 / len_squared
        } else {
            0.0
        };
        Self {
            origin: a,
            axis,
            scale,
            inverse_len_squared,
        }
    }

    fn distance_squared(&self, q: Point) -> f64 {
        let x = (q[0] - self.origin[0]) * self.scale[0];
        let y = (q[1] - self.origin[1]) * self.scale[1];
        let t = ((x * self.axis[0] + y * self.axis[1]) * self.inverse_len_squared).clamp(0.0, 1.0);
        let dx = x - t * self.axis[0];
        let dy = y - t * self.axis[1];
        dx * dx + dy * dy
    }
}

#[derive(Clone, Copy)]
struct Candidate {
    q: Point,
    chord: Point,
    heading: f64,
    engagement: f64,
    on_right: f64,
    turn: f64,
    length: f64,
}

struct TravelNode {
    point: Point,
    parent: usize,
    root: usize,
    depth: usize,
}

// The stock stamp cannot certify a link between lattice samples. Store each
// executed cutting chord in a forest and reuse exactly those chords in either
// direction. An LCA resolves a return through branches without a cutting move.
#[derive(Default)]
struct Retrace {
    nodes: Vec<TravelNode>,
    current: Option<usize>,
}

impl Retrace {
    fn add(&mut self, point: Point) -> usize {
        let i = self.nodes.len();
        let (parent, root, depth) = match self.current {
            Some(j) => (j, self.nodes[j].root, self.nodes[j].depth + 1),
            None => (i, i, 0),
        };
        self.nodes.push(TravelNode {
            point,
            parent,
            root,
            depth,
        });
        self.current = Some(i);
        i
    }

    fn route(&self, mut a: usize, mut b: usize) -> Option<Vec<usize>> {
        if self.nodes[a].root != self.nodes[b].root {
            return None;
        }
        let mut up = Vec::new();
        let mut down = Vec::new();
        while a != b {
            if self.nodes[a].depth >= self.nodes[b].depth {
                a = self.nodes[a].parent;
                up.push(a);
            } else {
                down.push(b);
                b = self.nodes[b].parent;
            }
        }
        up.extend(down.into_iter().rev());
        Some(up)
    }

    fn short_route(
        &self,
        mut a: usize,
        mut b: usize,
        domain: Domain,
        limit: f64,
    ) -> Option<Vec<usize>> {
        if self.nodes[a].root != self.nodes[b].root {
            return None;
        }
        let mut up = Vec::new();
        let mut down = Vec::new();
        let mut distance = 0.;
        while a != b {
            let upwards = self.nodes[a].depth >= self.nodes[b].depth;
            let i = if upwards { &mut a } else { &mut b };
            let parent = self.nodes[*i].parent;
            distance += norm(domain.delta(self.nodes[*i].point, self.nodes[parent].point));
            if distance > limit {
                return None;
            }
            if upwards {
                up.push(parent);
            } else {
                down.push(*i);
            }
            *i = parent;
        }
        up.extend(down.into_iter().rev());
        Some(up)
    }
}

type Cell = [i32; 2];

struct LinkLattice {
    origin: Point,
    pitch: Point,
    x_count: i32,
    y_count: i32,
    periodic: bool,
    // Once certified, subsequent cutting only preserves or grows clearance.
    confirmed: HashSet<Cell>,
}

impl LinkLattice {
    fn new(grid: &Grid, radius: f64) -> Self {
        let stride = (radius / (5. * grid.spacing[0])).round().max(1.) as i32;
        let x_count = (grid.size[0] - 1) / stride + 1;
        let y_count = (grid.size[1] + stride - 1) / stride;
        let pitch = [
            grid.spacing[0] * f64::from(stride),
            if grid.periodic {
                grid.spacing[1] * f64::from(grid.size[1]) / f64::from(y_count)
            } else {
                grid.spacing[1] * f64::from(stride)
            },
        ];
        Self {
            origin: grid.origin,
            pitch,
            x_count,
            y_count,
            periodic: grid.periodic,
            confirmed: HashSet::new(),
        }
    }

    fn point(&self, [x, y]: Cell) -> Point {
        [
            self.origin[0] + f64::from(x) * self.pitch[0],
            self.origin[1] + f64::from(y) * self.pitch[1],
        ]
    }

    fn near(&self, q: Point) -> Cell {
        [
            ((q[0] - self.origin[0]) / self.pitch[0]).round() as i32,
            ((q[1] - self.origin[1]) / self.pitch[1]).round() as i32,
        ]
    }

    fn certify(
        &mut self,
        cell: Cell,
        grid: &Grid,
        problem: &ChartProblem,
        rejected: &mut HashSet<Cell>,
    ) -> bool {
        let [x, y] = cell;
        if !(0..self.x_count).contains(&x) || (!self.periodic && !(0..self.y_count).contains(&y)) {
            return false;
        }
        let key = if self.periodic {
            [x, y.rem_euclid(self.y_count)]
        } else {
            cell
        };
        if self.confirmed.contains(&key) {
            return true;
        }
        if rejected.contains(&key) {
            return false;
        }
        let q = self.point(cell);
        let [sx, sy] = problem.scale(q);
        let half = (self.pitch[0] * sx).hypot(self.pitch[1] * sy) * 0.5;
        let bound = (self.pitch[0] * sx.max(1.)).hypot(self.pitch[1] * sy.max(1.)) * 0.5;
        // The expanded disks at the two endpoints cover every tool disk
        // placed along an adjacent edge, including its midpoint.
        let clear = problem.clearance(q) >= problem.tool_radius + bound
            && grid.swept_capsule(q, q, [sx, sy], problem.tool_radius + half);
        if clear {
            self.confirmed.insert(key);
        } else {
            rejected.insert(key);
        }
        clear
    }
}

struct Attachment {
    cell: Cell,
    distance: f64,
    // Exact-cut approach to the lattice. The cell centre is last.
    route: Vec<Point>,
}

#[derive(Clone, Copy)]
struct SearchNode {
    cell: Cell,
    cost: f64,
    bound: f64,
}

impl PartialEq for SearchNode {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for SearchNode {}
impl PartialOrd for SearchNode {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for SearchNode {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .bound
            .total_cmp(&self.bound)
            .then_with(|| other.cell.cmp(&self.cell))
            .then_with(|| other.cost.total_cmp(&self.cost))
    }
}

struct Visit {
    cost: f64,
    previous: Option<Cell>,
    start_attachment: usize,
}

struct Planner<'a> {
    problem: &'a ChartProblem,
    grid: Grid,
    arc: [Point; ARC_SAMPLES + 1],
    target: f64,
    h: f64,
    path: Path,
    pos: Point,
    trail: Retrace,
    lattice: Option<LinkLattice>,
    economic: bool,
    lattice_searches: usize,
    lattice_links: usize,
    frontier: Vec<usize>,
    helix_count: usize,
    spot_count: usize,
}

impl Planner<'_> {
    fn append(&mut self, to: Point, kind: Kind) -> usize {
        let to = if self.economic {
            self.near_reference(self.pos, to)
        } else {
            to
        };
        let mut removed = 0;
        if matches!(kind, Kind::Cut | Kind::Entry) {
            // Split a sweep to reevaluate a varying metric over the segment.
            // Constant shell metrics use a single exact elliptic capsule.
            let n = if matches!(self.problem.metric, Some(crate::problem::Metric::Local(_))) {
                (((to[0] - self.pos[0]).hypot(to[1] - self.pos[1]) / self.h).ceil() as usize).max(1)
            } else {
                1
            };
            for i in 0..n {
                let a = lerp(self.pos, to, i as f64 / n as f64);
                let b = lerp(self.pos, to, (i + 1) as f64 / n as f64);
                let scale = self.problem.scale(lerp(a, b, 0.5));
                removed += self.grid.stamp(a, b, scale, self.problem.tool_radius);
            }
            self.trail.add(to);
        } else if kind == Kind::Lift {
            self.trail.current = None;
        }
        self.path.moves.push(Move { to, kind });
        self.pos = to;
        removed
    }

    fn cut_run(&mut self, phase: CutPhase) {
        self.path.cut_runs.push(CutRun {
            first_move: self.path.moves.len(),
            phase,
        });
    }

    fn near_reference(&self, reference: Point, q: Point) -> Point {
        let delta = self.problem.domain.delta(reference, q);
        [reference[0] + delta[0], reference[1] + delta[1]]
    }

    fn allowed_segment(&self, a: Point, b: Point) -> bool {
        let spacing = self.h.max(0.05);
        let n = (((b[0] - a[0]).hypot(b[1] - a[1]) / spacing).ceil() as usize).max(1);
        (1..=n).all(|i| self.problem.allowed(lerp(a, b, i as f64 / n as f64)))
    }

    fn initial_air(&self, a: Point, b: Point) -> bool {
        if !self.problem.allowed(a) || !self.allowed_segment(a, b) {
            return false;
        }
        // A midpoint disk expanded by half the span encloses the swept tool.
        let m = lerp(a, b, 0.5);
        let scale = self.problem.scale(m);
        let half_span = 0.5 * ((b[0] - a[0]) * scale[0]).hypot((b[1] - a[1]) * scale[1]);
        self.problem
            .initial_material
            .signed_distance(self.problem.domain, m, scale)
            <= -(self.problem.tool_radius + half_span)
    }

    fn certified_link(&self, a: Point, b: Point) -> bool {
        norm([b[0] - a[0], b[1] - a[1]]) <= self.problem.tool_radius * 20.
            && !matches!(self.problem.metric, Some(Metric::Local(_)))
            && self
                .grid
                .swept_capsule(a, b, self.problem.scale(a), self.problem.tool_radius)
            && self.allowed_segment(a, b)
    }

    fn go_to_node(&mut self, goal: usize) {
        if self.economic {
            self.go_to_economically(goal);
            return;
        }
        let point = self.trail.nodes[goal].point;
        if point == self.pos {
            // A change of heading at a meeting is a feed transition.
        } else if self.certified_link(self.pos, point) {
            self.append(point, Kind::Link);
        } else if let Some(mut route) = self.trail.current.and_then(|i| self.trail.route(i, goal)) {
            route.insert(0, self.trail.current.unwrap());
            // Exact approach and exit chords carry a local tangent contact.
            // When the full direct chord cannot prove clearance, try joining
            // earlier interior vertices, retaining exact ends. Search stays
            // bounded regardless of how long the original retrace is.
            let mut shortcut = None;
            if route.len() > 16 {
                let offsets = [0, 4, 12, 28, 60, 124];
                'ends: for i in offsets {
                    for tail in offsets {
                        let j = route.len().saturating_sub(tail + 1);
                        if j <= i + 12 {
                            continue;
                        }
                        let a = self.trail.nodes[route[i]].point;
                        let b = self.trail.nodes[route[j]].point;
                        if self.certified_link(a, b) {
                            shortcut = Some((i, j));
                            break 'ends;
                        }
                    }
                }
            }
            if let Some((i, j)) = shortcut {
                route.drain(i + 1..j);
            }
            for j in route.into_iter().skip(1) {
                let point = self.trail.nodes[j].point;
                if point != self.pos {
                    self.append(point, Kind::Link);
                }
            }
        } else {
            self.append(point, Kind::Lift);
        }
        self.trail.current = Some(goal);
    }

    fn attachments(
        &self,
        lattice: &mut LinkLattice,
        rejected: &mut HashSet<Cell>,
        mut node: usize,
        end: Point,
        opposite: Point,
        limit: f64,
    ) -> Vec<Attachment> {
        let mut attachments: Vec<Attachment> = Vec::new();
        let mut travelled = 0.;
        let mut q = end;
        let mut prefix = Vec::new();
        for i in 0..16 {
            if travelled > limit.min(self.problem.tool_radius) {
                break;
            }
            if matches!(i, 0 | 1 | 3 | 7 | 15) {
                let [x, y] = lattice.near(q);
                for [dx, dy] in [
                    [0, 0],
                    [1, 0],
                    [-1, 0],
                    [0, 1],
                    [0, -1],
                    [1, 1],
                    [-1, -1],
                    [1, -1],
                    [-1, 1],
                ] {
                    let cell = [x + dx, y + dy];
                    let centre = lattice.point(cell);
                    let distance = travelled + norm([centre[0] - q[0], centre[1] - q[1]]);
                    if distance + norm([centre[0] - opposite[0], centre[1] - opposite[1]]) > limit
                        || attachments
                            .iter()
                            .any(|a| a.cell == cell && a.distance <= distance)
                        || !lattice.certify(cell, &self.grid, self.problem, rejected)
                        || !self.certified_link(q, centre)
                    {
                        continue;
                    }
                    let mut route = prefix.clone();
                    route.push(centre);
                    attachments.retain(|a| a.cell != cell);
                    attachments.push(Attachment {
                        cell,
                        distance,
                        route,
                    });
                }
                // Avoid spending time finding distant alternatives when the
                // exact approach already joins a few certified neighbours.
                if attachments.len() >= 3 {
                    break;
                }
            }
            let parent = self.trail.nodes[node].parent;
            if node == parent {
                break;
            }
            let p = self.near_reference(q, self.trail.nodes[parent].point);
            travelled += norm([p[0] - q[0], p[1] - q[1]]);
            prefix.push(p);
            q = p;
            node = parent;
        }
        attachments
    }

    fn shortest_link(
        &self,
        lattice: &mut LinkLattice,
        start: usize,
        goal: usize,
        target: Point,
        limit: f64,
    ) -> Option<Vec<Point>> {
        let mut rejected = HashSet::new();
        let starts = self.attachments(lattice, &mut rejected, start, self.pos, target, limit);
        if starts.is_empty() {
            return None;
        }
        let goals = self.attachments(lattice, &mut rejected, goal, target, self.pos, limit);
        if goals.is_empty() {
            return None;
        }

        let heuristic = |q: Point| norm([q[0] - target[0], q[1] - target[1]]);
        let mut frontier = BinaryHeap::new();
        let mut visits = HashMap::new();
        for (i, a) in starts.iter().enumerate() {
            visits.insert(
                a.cell,
                Visit {
                    cost: a.distance,
                    previous: None,
                    start_attachment: i,
                },
            );
            frontier.push(SearchNode {
                cell: a.cell,
                cost: a.distance,
                bound: a.distance + heuristic(lattice.point(a.cell)),
            });
        }
        let mut best = None;
        let mut bound = limit;
        let mut expanded = 0;
        while let Some(node) = frontier.pop() {
            if node.bound > bound || expanded >= 2048 {
                break;
            }
            let visit = &visits[&node.cell];
            if visit.cost < node.cost {
                continue;
            }
            expanded += 1;
            let start_attachment = visit.start_attachment;
            let [x, y] = node.cell;
            let q = lattice.point(node.cell);
            for (i, goal) in goals.iter().enumerate() {
                let candidate = node.cost + goal.distance;
                if goal.cell == node.cell && candidate <= bound {
                    bound = candidate;
                    best = Some((i, node.cell));
                }
            }
            for [dx, dy] in [
                [1, 0],
                [-1, 0],
                [0, 1],
                [0, -1],
                [1, 1],
                [-1, -1],
                [1, -1],
                [-1, 1],
            ] {
                let cell = [x + dx, y + dy];
                let end = lattice.point(cell);
                let cost = node.cost + norm([end[0] - q[0], end[1] - q[1]]);
                let estimate = cost + heuristic(end);
                if estimate > bound
                    || visits.get(&cell).is_some_and(|old| old.cost <= cost)
                    || !lattice.certify(cell, &self.grid, self.problem, &mut rejected)
                {
                    continue;
                }
                visits.insert(
                    cell,
                    Visit {
                        cost,
                        start_attachment,
                        previous: Some(node.cell),
                    },
                );
                frontier.push(SearchNode {
                    cell,
                    cost,
                    bound: estimate,
                });
            }
        }
        let (goal_index, mut cell) = best?;
        let mut middle = Vec::new();
        while let Some(previous) = visits[&cell].previous {
            middle.push(lattice.point(cell));
            cell = previous;
        }
        let mut route = starts[visits[&cell].start_attachment].route.clone();
        route.extend(middle.into_iter().rev());
        let tail = &goals[goal_index].route;
        route.extend(tail[..tail.len() - 1].iter().rev().copied());
        route.push(target);
        Some(route)
    }

    fn go_to_economically(&mut self, goal: usize) {
        let start = self.trail.current;
        let target = self.near_reference(self.pos, self.trail.nodes[goal].point);
        let displacement = [target[0] - self.pos[0], target[1] - self.pos[1]];
        if norm(displacement) <= 1e-10 {
            self.trail.current = Some(goal);
            return;
        }
        let lift = lift_seconds(displacement);
        let limit = lift * CUT_FEED;
        let mut best = None;
        if norm(displacement) <= limit {
            let direct = [target];
            if link_seconds(self.pos, &direct) <= lift && self.certified_link(self.pos, target) {
                best = Some(direct.to_vec());
            } else if let Some(start) = start {
                let mut fastest = lift;
                if let Some(route) = self
                    .trail
                    .short_route(start, goal, self.problem.domain, limit)
                {
                    let mut previous = self.pos;
                    let route: Vec<_> = route
                        .into_iter()
                        .map(|i| {
                            previous = self.near_reference(previous, self.trail.nodes[i].point);
                            previous
                        })
                        .collect();
                    let seconds = link_seconds(self.pos, &route);
                    if seconds <= fastest {
                        fastest = seconds;
                        best = Some(route);
                    }
                }
                // A bounded Euclidean shortest path can often replace a
                // longer winding retrace. Every candidate is timed afterward
                // with the same acceleration/corner model as a direct link.
                if norm(displacement) <= fastest * CUT_FEED
                    && !matches!(self.problem.metric, Some(Metric::Local(_)))
                    && let Some(mut lattice) = self.lattice.take()
                {
                    self.lattice_searches += 1;
                    let route =
                        self.shortest_link(&mut lattice, start, goal, target, fastest * CUT_FEED);
                    self.lattice = Some(lattice);
                    if let Some(route) = route
                        && link_seconds(self.pos, &route) <= fastest
                    {
                        self.lattice_links += 1;
                        best = Some(route);
                    }
                }
            }
        }
        if let Some(route) = best {
            for q in route {
                if norm(self.problem.domain.delta(self.pos, q)) > 1e-10 {
                    self.append(q, Kind::Link);
                }
            }
        } else {
            self.append(target, Kind::Lift);
        }
        self.trail.current = Some(goal);
    }

    fn arc_load(&self, q: Point, heading: f64) -> (f64, f64) {
        let [sx, sy] = self.problem.scale(q);
        let (sin, cos) = heading.sin_cos();
        let rx = self.problem.tool_radius / sx;
        let ry = self.problem.tool_radius / sy;
        let value = |[x, y]: Point| {
            self.grid.sample([
                q[0] + rx * (cos * x - sin * y),
                q[1] + ry * (sin * x + cos * y),
            ])
        };
        let mut prior = value(self.arc[0]);
        let mut load = 0.0;
        let mut right = 0.0;
        for (i, &u) in self.arc[1..].iter().enumerate() {
            let next = value(u);
            let fraction = match (prior > 0.0, next > 0.0) {
                (true, true) => 1.0,
                (false, false) => 0.0,
                (true, false) => prior / (prior - next),
                (false, true) => next / (next - prior),
            };
            load += fraction;
            if i < ARC_SAMPLES / 2 {
                right += fraction;
            }
            prior = next;
        }
        let increment = PI / ARC_SAMPLES as f64;
        (load * increment, right * increment)
    }

    fn candidate(
        &self,
        from: Point,
        base: f64,
        turn: f64,
        len: f64,
        prior: Option<Candidate>,
    ) -> Option<Candidate> {
        let heading = base + turn;
        let (s, c) = heading.sin_cos();
        let [sx, sy] = self.problem.scale(from);
        let q = [from[0] + len * c / sx, from[1] + len * s / sy];
        let chord = [q[0] - from[0], q[1] - from[1]];
        if self.economic
            && let Some(prior) = prior
        {
            let a = [prior.chord[0] * sx, prior.chord[1] * sy];
            let b = [chord[0] * sx, chord[1] * sy];
            let sin = (a[0] * b[1] - a[1] * b[0]).abs() / (norm(a) * norm(b));
            let span = norm([a[0] + b[0], a[1] + b[1]]);
            if span < 2. * self.problem.min_cut_radius * sin
                || (sin < 1e-12 && a[0] * b[0] + a[1] * b[1] < 0.)
            {
                return None;
            }
        }
        if !self.allowed_segment(from, q) {
            return None;
        }
        let (engagement, on_right) = self.arc_load(q, heading);
        Some(Candidate {
            q,
            chord,
            heading,
            engagement,
            on_right,
            turn,
            length: len,
        })
    }

    fn score(&self, c: Candidate, has_heading: bool) -> f64 {
        if c.engagement > self.target * 1.07 || c.engagement < 2.5_f64.to_radians() {
            return f64::INFINITY;
        }
        let wrong_side = match self.problem.cutting_sense {
            CuttingSense::Climb => c.engagement - c.on_right,
            _ => c.on_right,
        };
        let turn_cost = if has_heading {
            c.turn.abs() * 0.14
        } else {
            0.0
        };
        (c.engagement - self.target).abs() + wrong_side * 0.20 + turn_cost
    }

    fn step(&self, from: Point, previous: Option<Candidate>) -> Option<Candidate> {
        let base_len = (self.h * 1.8).max(self.problem.tool_radius / 19.0);
        let tangent = previous.map_or(0.0, |c| c.heading);
        let len = base_len / (1.0 + 0.5 * previous.map_or(0.0, |c| c.turn.abs()));
        let has_heading = previous.is_some();
        let mut best = None;
        let mut best_score = f64::INFINITY;
        for len in [len, len * 0.65] {
            let (extent, count) = if let Some(prior) = previous {
                let average_chord = 0.5 * (len + prior.length);
                ((average_chord / self.problem.min_cut_radius).min(PI), 6)
            } else {
                (PI, 24)
            };
            let mut prior: Option<Candidate> = None;
            for i in 0..=count {
                let turn = extent * (2.0 * f64::from(i) / f64::from(count) - 1.0);
                let Some(c) = self.candidate(from, tangent, turn, len, previous) else {
                    prior = None;
                    continue;
                };
                let score = self.score(c, has_heading);
                if score < best_score {
                    best = Some(c);
                    best_score = score;
                }
                if let Some(a) = prior {
                    let on_opposite_sides =
                        (a.engagement > self.target) != (c.engagement > self.target);
                    if on_opposite_sides {
                        let (mut lo, mut hi) = (a, c);
                        for _ in 0..5 {
                            let mid = (lo.turn + hi.turn) * 0.5;
                            let Some(probe) = self.candidate(from, tangent, mid, len, previous)
                            else {
                                break;
                            };
                            let score = self.score(probe, has_heading);
                            if score < best_score {
                                best = Some(probe);
                                best_score = score;
                            }
                            if (lo.engagement > self.target) == (probe.engagement > self.target) {
                                lo = probe;
                            } else {
                                hi = probe;
                            }
                        }
                    }
                }
                prior = Some(c);
            }
            if best_score < 12.0_f64.to_radians() || !has_heading {
                break;
            }
        }
        best
    }

    fn enter(&mut self, center: Point) {
        let center = if self.path.start.is_some() {
            self.near_reference(self.pos, center)
        } else {
            center
        };
        let [sx, sy] = self.problem.scale(center);
        let max_radius = (self.problem.clearance(center) - self.problem.tool_radius) * 0.85;
        let mut radius = (self.problem.tool_radius * 0.36).min(max_radius);
        while radius >= self.problem.tool_radius * 0.06 {
            let sign = if matches!(self.problem.cutting_sense, CuttingSense::Climb) {
                -1.0
            } else {
                1.0
            };
            let n = ((TAU * radius / (self.problem.tool_radius * 0.08)).ceil() as usize).max(16);
            let points: Vec<_> = (0..=n)
                .map(|i| {
                    let angle = sign * TAU * i as f64 / n as f64;
                    [
                        center[0] + radius * angle.cos() / sx,
                        center[1] + radius * angle.sin() / sy,
                    ]
                })
                .collect();
            if points
                .windows(2)
                .all(|edge| self.allowed_segment(edge[0], edge[1]))
            {
                self.begin_entry(points[0], EntryKind::Helix);
                for &point in &points[1..] {
                    self.append(point, Kind::Entry);
                    self.frontier.push(self.trail.current.unwrap());
                }
                self.helix_count += 1;
                return;
            }
            radius *= 0.65;
        }
        self.begin_entry(center, EntryKind::Plunge);
        self.frontier.push(self.trail.current.unwrap());
        self.spot_count += 1;
    }

    fn begin_entry(&mut self, point: Point, kind: EntryKind) {
        if self.path.start.is_none() {
            self.path.start = Some(point);
            self.pos = point;
        } else {
            self.append(point, Kind::Lift);
        }
        self.path.entries.push(EntryEvent {
            first_move: self.path.moves.len(),
            kind,
        });
        self.append(point, Kind::Entry);
    }

    fn cut_pass(&mut self, start: usize, first: Candidate, max_moves: usize) -> bool {
        self.go_to_node(start);
        let mut next = first;
        let mut stalled = 0;
        let mut index = 0;
        loop {
            if self.trail.nodes.len() >= max_moves || self.path.moves.len() >= 1_000_000 {
                return false;
            }
            if index == 0 {
                self.cut_run(CutPhase::Main);
            }
            let pos = self.near_reference(self.pos, next.q);
            let new_material = self.append(pos, Kind::Cut);
            if index % 3 == 0 {
                self.frontier.push(self.trail.current.unwrap());
            }
            stalled = if new_material == 0 { stalled + 1 } else { 0 };
            if stalled >= 3 {
                return true;
            }
            let Some(advance) = self.step(pos, Some(next)) else {
                return true;
            };
            next = advance;
            index += 1;
        }
    }

    fn next_pass(&mut self) -> Option<(usize, Candidate)> {
        if let Some(first) = self.step(self.pos, None) {
            return Some((self.trail.current?, first));
        }
        while let Some(past) = self.frontier.pop() {
            let start = self.trail.nodes[past].point;
            if let Some(first) = self.step(start, None) {
                return Some((past, first));
            }
        }
        None
    }

    fn count_remaining_nodes(&self) -> usize {
        self.grid.signed.iter().filter(|&&v| v > 0.0).count()
    }

    fn recovery_center(&self, stock: Point) -> Option<Point> {
        let radius = self.problem.tool_radius;
        let scale = self.problem.scale(stock);
        let mut q = stock;
        for _ in 0..8 {
            let margin = self.problem.clearance(q) - radius;
            if margin >= 0.000_000_1 {
                let delta = self.problem.domain.delta(stock, q);
                if (delta[0] * scale[0]).hypot(delta[1] * scale[1]) <= radius - 1e-7 {
                    return Some(q);
                }
                return None;
            }
            let eps = 0.001;
            let dx = self.problem.clearance([q[0] + eps, q[1]])
                - self.problem.clearance([q[0] - eps, q[1]]);
            let dy = self.problem.clearance([q[0], q[1] + eps])
                - self.problem.clearance([q[0], q[1] - eps]);
            let slope2 = dx * dx + dy * dy;
            if slope2 < 1e-12 {
                break;
            }
            let step = 2. * eps * (0.000_000_2 - margin) / slope2;
            q = [q[0] + dx * step, q[1] + dy * step];
        }
        None
    }

    fn connector(&self, target: Point) -> Option<(usize, Point)> {
        let radius = self.problem.tool_radius;
        let current = self.trail.current?;
        let root = self.trail.nodes[current].root;
        for same_root in [true, false] {
            let mut best = None;
            let mut bound = 4. * radius;
            for (i, source) in self.trail.nodes.iter().enumerate().rev() {
                if (source.root == root) != same_root {
                    continue;
                }
                let delta = self.problem.domain.delta(source.point, target);
                let distance = norm(delta);
                if distance >= bound || distance <= 1e-8 {
                    continue;
                }
                let end = [source.point[0] + delta[0], source.point[1] + delta[1]];
                if self.allowed_segment(source.point, end) {
                    if i == current && distance <= radius {
                        return Some((i, end));
                    }
                    best = Some((i, end));
                    bound = distance;
                }
            }
            if best.is_some() {
                return best;
            }
        }
        None
    }

    fn recovery_sweep(problem: &ChartProblem, raster: &mut Grid, a: Point, b: Point) {
        let n = if matches!(problem.metric, Some(Metric::Local(_))) {
            (norm([b[0] - a[0], b[1] - a[1]]) / raster.spacing[0])
                .ceil()
                .max(1.) as usize
        } else {
            1
        };
        for i in 0..n {
            let p = lerp(a, b, i as f64 / n as f64);
            let q = lerp(a, b, (i + 1) as f64 / n as f64);
            raster.clear_rows(p, q, problem.scale(lerp(p, q, 0.5)), problem.tool_radius);
        }
    }

    fn recover(&mut self) -> Result<(), String> {
        let mut fine = Grid::new(self.problem, self.problem.tool_radius / 128.)?;
        let Some(mut last) = self.path.start else {
            return Ok(());
        };
        for motion in &self.path.moves {
            if matches!(motion.kind, Kind::Cut | Kind::Entry) {
                Self::recovery_sweep(self.problem, &mut fine, last, motion.to);
            }
            last = motion.to;
        }
        let mut motions = 0;
        let mut probes = 0;
        for y in 0..fine.size[1] {
            for x in 0..fine.size[0] {
                if fine.value(x, y) <= 0. {
                    continue;
                }
                probes += 1;
                let stock = fine.node(x, y);
                let Some(q) = self.recovery_center(stock) else {
                    continue;
                };
                let Some((start, end)) = self.connector(q) else {
                    continue;
                };
                let previous = self.trail.nodes[start].point;
                self.go_to_node(start);
                self.cut_run(CutPhase::Recovery);
                self.append(end, Kind::Cut);
                Self::recovery_sweep(self.problem, &mut fine, previous, end);
                motions += 1;
                if self.path.moves.len() >= 1_000_000 {
                    self.path.failure =
                        Some("Raster remnant recovery move budget exhausted".into());
                    return Ok(());
                }
            }
        }
        self.path.notes.push(format!(
            "Remnant recovery tested {probes} residual nodes at tool radius / 128 and added {motions} cutting moves."
        ));
        Ok(())
    }
}

fn lerp(a: Point, b: Point, t: f64) -> Point {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

fn norm(p: Point) -> f64 {
    p[0].hypot(p[1])
}

// Search every tile using clearance's one-Lipschitz bound (in physical
// coordinates) before accepting a center. A coarse center that misses a
// thin admissible region cannot prune the tile. Subdivision ends at h/16.
fn entry_candidates(problem: &ChartProblem, grid: &Grid) -> Vec<Point> {
    fn find(problem: &ChartProblem, grid: &Grid, q: Point, half: Point) -> Option<(f64, Point)> {
        let clearance = problem.clearance(q);
        let [sx, sy] = problem.scale(q);
        let extent = (half[0] * sx.max(1.)).hypot(half[1] * sy.max(1.));
        if clearance + extent < problem.tool_radius - 0.000_002 {
            return None;
        }
        if problem.allowed(q) && grid.sample(q) > 0.0 {
            return Some((clearance, q));
        }
        if half[0].max(half[1]) <= grid.spacing[0] / 32. {
            return None;
        }
        // A tile well within old clearance does not need a fresh entry.
        // There is no such pruning for tiles that miss the allowed-centre set.
        if clearance > problem.tool_radius
            && grid.sample(q) <= 0.0
            && !problem.initial_material.contains(problem.domain, q)
        {
            let distance = problem
                .initial_material
                .signed_distance(problem.domain, q, [1., 1.]);
            if distance < -half[0].hypot(half[1]) {
                return None;
            }
        }
        let child = [half[0] / 2., half[1] / 2.];
        for [x, y] in [[-1., -1.], [1., -1.], [-1., 1.], [1., 1.]] {
            if let Some(center) = find(
                problem,
                grid,
                [q[0] + x * child[0], q[1] + y * child[1]],
                child,
            ) {
                return Some(center);
            }
        }
        None
    }

    let [lo, hi] = problem.bounds();
    let pitch = problem.tool_radius * 0.5;
    let nx = ((hi[0] - lo[0]) / pitch).ceil() as usize;
    let ny = ((hi[1] - lo[1]) / pitch).ceil() as usize;
    let dx = (hi[0] - lo[0]) / nx as f64;
    let dy = (hi[1] - lo[1]) / ny as f64;
    let mut centers = Vec::new();
    for y in 0..ny {
        for x in 0..nx {
            let q = [lo[0] + (x as f64 + 0.5) * dx, lo[1] + (y as f64 + 0.5) * dy];
            if let Some(center) = find(problem, grid, q, [dx / 2., dy / 2.]) {
                centers.push(center);
            }
        }
    }
    // Equal clearances can exchange ulps when a polygon is re-originated.
    centers.sort_by_key(|&(clearance, _)| std::cmp::Reverse((clearance * 1e7).round() as i64));
    centers.into_iter().map(|(_, q)| q).collect()
}

pub fn run(problem: &ChartProblem, cells_per_radius: usize) -> Result<Path, String> {
    run_with_policy(problem, cells_per_radius, true)
}

pub fn run_always_stay_down(
    problem: &ChartProblem,
    cells_per_radius: usize,
) -> Result<Path, String> {
    run_with_policy(problem, cells_per_radius, false)
}

fn run_with_policy(
    problem: &ChartProblem,
    cells_per_radius: usize,
    economic: bool,
) -> Result<Path, String> {
    if cells_per_radius == 0 || !problem.tool_radius.is_finite() || problem.tool_radius <= 0.0 {
        return Err("tool radius and cells per radius must be positive".into());
    }
    // The cut lattice stays fixed modulo its row pitch. Choose its numbering
    // relative to a geometric anchor so integer-row translations translate
    // tie breaks too. Work near zero to make equivalent geometry arithmetic
    // stable. Local metric callbacks retain their supplied chart coordinates.
    let Domain::Periodic { period } = problem.domain else {
        return run_chart(problem, cells_per_radius, economic);
    };
    if matches!(problem.metric, Some(Metric::Local(_))) {
        return run_chart(problem, cells_per_radius, economic);
    }
    let pitch = period / (period * cells_per_radius as f64 / problem.tool_radius).ceil();
    let anchor = problem
        .entry_anchor
        .map(|q| q[1])
        .or_else(|| problem.region.polygons.first()?.outer.first().map(|q| q[1]))
        .unwrap_or(problem.chart_origin);
    let shift = problem.chart_origin + ((anchor - problem.chart_origin) / pitch).round() * pitch;
    let relative = |y: f64| ((y - shift) * 1e11).round() / 1e11;
    let mut local = problem.clone();
    local.chart_origin = 0.;
    for region in [&mut local.region, &mut local.initial_material] {
        for polygon in &mut region.polygons {
            for q in polygon
                .outer
                .iter_mut()
                .chain(polygon.holes.iter_mut().flatten())
            {
                q[1] = relative(q[1]);
            }
        }
    }
    if let Some(ref mut q) = local.open_entry {
        q[1] = relative(q[1]);
    }
    let mut path = run_chart(&local, cells_per_radius, economic)?;
    for q in path
        .start
        .iter_mut()
        .chain(path.moves.iter_mut().map(|m| &mut m.to))
    {
        q[1] += shift;
    }
    Ok(path)
}

fn run_chart(
    problem: &ChartProblem,
    cells_per_radius: usize,
    economic: bool,
) -> Result<Path, String> {
    if cells_per_radius == 0 || !problem.tool_radius.is_finite() || problem.tool_radius <= 0.0 {
        return Err("tool radius and cells per radius must be positive".into());
    }
    let h = problem.tool_radius / cells_per_radius as f64;
    let grid = Grid::new(problem, h)?;
    let lattice = economic.then(|| LinkLattice::new(&grid, problem.tool_radius));
    let centers = entry_candidates(problem, &grid);
    let initial_nodes = grid.signed.iter().filter(|&&v| v > 0.0).count();
    let arc = std::array::from_fn(|i| {
        let phi = -FRAC_PI_2 + PI * i as f64 / ARC_SAMPLES as f64;
        [phi.cos(), phi.sin()]
    });
    let mut planner = Planner {
        problem,
        grid,
        arc,
        target: problem.target_deg.to_radians(),
        h,
        path: Path::default(),
        pos: [0.0; 2],
        trail: Retrace::default(),
        lattice,
        economic,
        lattice_searches: 0,
        lattice_links: 0,
        frontier: Vec::new(),
        helix_count: 0,
        spot_count: 0,
    };
    if let Some(open) = problem.open_entry {
        if planner.initial_air(open, open) {
            planner.path.start = Some(open);
            planner.pos = open;
            // Seek material from outside stock without a plunge or helix.
            let scale = problem.scale(open);
            let mut best = None;
            for i in 0..48 {
                let angle = TAU * f64::from(i) / 48.0;
                let mut prior = open;
                for j in 1..=64 {
                    let distance = f64::from(j) * problem.tool_radius / 16.0;
                    let next = [
                        open[0] + distance * angle.cos() / scale[0],
                        open[1] + distance * angle.sin() / scale[1],
                    ];
                    if !planner.initial_air(prior, next) {
                        if let Some(first) = planner.step(prior, None) {
                            if best.as_ref().is_none_or(|&(old, _, _)| distance < old) {
                                best = Some((distance, prior, first));
                            }
                        }
                        break;
                    }
                    prior = next;
                }
            }
            if let Some((_, start, first)) = best {
                planner.path.entries.push(EntryEvent {
                    first_move: planner.path.moves.len(),
                    kind: EntryKind::Outside,
                });
                planner.append(start, Kind::Entry);
                planner.cut_pass(planner.trail.current.unwrap(), first, 250_000);
            } else {
                planner.path.start = None;
            }
        }
    }
    let max_moves = (initial_nodes * 4).clamp(4000, 250_000);
    let mut next_entry = centers.into_iter();
    let mut idle_passes = 0;
    loop {
        if planner.path.start.is_some() {
            let before = planner.path.moves.len();
            if let Some((start, first)) = planner.next_pass() {
                if !planner.cut_pass(start, first, max_moves) {
                    planner.path.failure = Some("Raster move budget exhausted".into());
                    break;
                }
                idle_passes = if planner.path.moves.len() - before < 4 {
                    idle_passes + 1
                } else {
                    0
                };
                if idle_passes < 4 {
                    continue;
                }
            }
        }
        let candidate = next_entry.find(|&p| {
            if planner.grid.sample(p) <= 0.0 {
                return false;
            }
            if planner.path.start.is_none() {
                return true;
            }
            // Subsequent entries must be in materially wide uncut stock.
            let radius = problem.tool_radius * 0.28;
            let scale = problem.scale(p);
            (0..8).all(|i| {
                let angle = f64::from(i) * TAU / 8.0;
                planner.grid.sample([
                    p[0] + radius * angle.cos() / scale[0],
                    p[1] + radius * angle.sin() / scale[1],
                ]) > 0.0
            })
        });
        let Some(center) = candidate else {
            break;
        };
        if let Some((start, end)) = planner.connector(center) {
            planner.go_to_node(start);
            planner.cut_run(CutPhase::Recovery);
            planner.append(end, Kind::Cut);
            planner.frontier.push(planner.trail.current.unwrap());
        } else {
            planner.enter(center);
        }
        idle_passes = 0;
    }
    if planner.path.failure.is_none() {
        planner.recover()?;
    }
    let remaining = planner.count_remaining_nodes();
    planner.path.notes.push(format!(
        "Planner lattice pitch {:.5} × {:.5} mm; {} initially occupied nodes, {remaining} remaining; {} helical and {} spot entries.",
        planner.grid.spacing[0], planner.grid.spacing[1], initial_nodes, planner.helix_count, planner.spot_count
    ));
    planner.path.notes.push(if economic {
        format!("Rest-to-rest link time is compared to lift time. A* on a cleared centre lattice supplied {} links in {} searches. Paths attach through exact cut history and certified capsules. Connected remnant work is emitted as Cut.", planner.lattice_links, planner.lattice_searches)
    } else {
        "Always stay down when a candidate exists, using certified swept capsules and exact retracing. Connected remnant work is emitted as Cut.".into()
    });
    Ok(planner.path)
}
