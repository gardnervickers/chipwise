//! Unprojected point queries into the commanded, time-ordered sweep history.
use super::{PlanningStock, PoseMove};
use crate::{sweep::Sweep, tool::Layer};
use chipwise_kinematics::{Point, Pose, add, cross, dot, norm, normalize, rotate, scale, sub};

/// The unprojected removal envelopes, indexed for repeated chronological probes.
pub struct EngagementReplay {
    sweeps: Vec<Envelope>,
    nodes: Vec<Node>,
}

impl EngagementReplay {
    pub(super) fn new(stock: &PlanningStock) -> Self {
        let grid = stock.stock.grid;
        let mut envelopes = Vec::new();
        let mut block = stock.geometry.as_deref();
        while let Some(entry) = block {
            for motion in &entry.moves {
                if let Some(layers) = motion.tool.and_then(|id| entry.layers.get(&id)) {
                    let turn = Turn::new(motion);
                    for &layer in layers {
                        let sweep = Envelope::new(turn, layer);
                        if (0..3).all(|i| {
                            sweep.bounds.min[i] <= grid.max[i] && sweep.bounds.max[i] >= grid.min[i]
                        }) {
                            envelopes.push(sweep);
                        }
                    }
                }
            }
            block = entry.previous.as_deref();
        }
        let mut nodes = Vec::new();
        if !envelopes.is_empty() {
            Self::build(&mut envelopes, &mut nodes, 0);
        }
        Self {
            sweeps: envelopes,
            nodes,
        }
    }

    /// Whether at least one tool envelope contains the point strictly before
    /// the supplied time. This deliberately ignores stock occupancy. Fixed
    /// axes use the quadratic translated-slab test. Changing axes require a
    /// certified interior intersection of the continuous pose sweep.
    pub fn removed_before(&self, point: Point, time: f64) -> bool {
        !self.nodes.is_empty() && self.query(0, point, time)
    }

    /// Fill one removal flag per point using a common time. Each point keeps
    /// the scalar traversal's left-before-right and leaf sweep order.
    pub fn removed_before_batch(&self, points: &[Point], time: f64, removed: &mut [bool]) {
        assert_eq!(points.len(), removed.len());
        for (points, removed) in points.chunks(64).zip(removed.chunks_mut(64)) {
            let mask = self.removed_before_mask(points, time, u64::MAX);
            for (i, removed) in removed.iter_mut().enumerate() {
                *removed = mask & (1 << i) != 0;
            }
        }
    }

    /// The removal bits for at most 64 points. Only input indices selected
    /// by `active` are queried. Each result bit uses the same index.
    pub fn removed_before_mask(&self, points: &[Point], time: f64, active: u64) -> u64 {
        assert!(points.len() <= 64);
        let Some(root) = self.nodes.first() else {
            return 0;
        };
        let started = time > root.start;
        if points.is_empty() || !started {
            return 0;
        }
        let mut active = active & (u64::MAX >> (64 - points.len()));
        if active.count_ones() >= 16 {
            return self.query_packet(0, points, time, active);
        }
        let mut hit = 0;
        while active != 0 {
            let i = active.trailing_zeros();
            active &= active - 1;
            if self.query(0, points[i as usize], time) {
                hit |= 1 << i;
            }
        }
        hit
    }

    fn query_packet(&self, index: usize, points: &[Point], time: f64, mut live: u64) -> u64 {
        let node = &self.nodes[index];
        let started = time > node.start;
        if live == 0 || !started {
            return 0;
        }
        if live.is_power_of_two() {
            return if self.query(index, points[live.trailing_zeros() as usize], time) {
                live
            } else {
                0
            };
        }
        let mut inside = 0_u64;
        while live != 0 {
            let i = live.trailing_zeros();
            live &= live - 1;
            if node.bounds.contains(points[i as usize]) {
                inside |= 1 << i;
            }
        }
        match node.children {
            Children::Leaf(first, last) => {
                let mut hit = 0;
                while inside != 0 {
                    let i = inside.trailing_zeros();
                    inside &= inside - 1;
                    if self.sweeps[first..last]
                        .iter()
                        .any(|s| s.covers(points[i as usize], time))
                    {
                        hit |= 1 << i;
                    }
                }
                hit
            }
            Children::Branch(right) => {
                let left = self.query_packet(index + 1, points, time, inside);
                left | self.query_packet(right, points, time, inside & !left)
            }
        }
    }

    fn query(&self, index: usize, p: Point, time: f64) -> bool {
        let node = &self.nodes[index];
        time > node.start
            && node.bounds.contains(p)
            && match node.children {
                Children::Leaf(first, last) => {
                    self.sweeps[first..last].iter().any(|s| s.covers(p, time))
                }
                Children::Branch(right) => {
                    self.query(index + 1, p, time) || self.query(right, p, time)
                }
            }
    }

    fn build(sweeps: &mut [Envelope], nodes: &mut Vec<Node>, offset: usize) {
        let mut bounds = sweeps[0].bounds;
        let mut start = sweeps[0].turn.start;
        for sweep in &sweeps[1..] {
            bounds = bounds.union(sweep.bounds);
            start = start.min(sweep.turn.start);
        }
        let index = nodes.len();
        nodes.push(Node {
            bounds,
            start,
            children: Children::Leaf(offset, offset + sweeps.len()),
        });
        if sweeps.len() <= 4 {
            return;
        }
        let span = sub(bounds.max, bounds.min);
        let axis = (0..3)
            .max_by(|&a, &b| span[a].total_cmp(&span[b]))
            .unwrap_or(0);
        let mid = sweeps.len() / 2;
        sweeps.select_nth_unstable_by(mid, |a, b| {
            let at = |s: &Envelope| s.bounds.min[axis].midpoint(s.bounds.max[axis]);
            at(a)
                .total_cmp(&at(b))
                .then(a.turn.start.total_cmp(&b.turn.start))
        });
        let (lo, hi) = sweeps.split_at_mut(mid);
        Self::build(lo, nodes, offset);
        let right = nodes.len();
        Self::build(hi, nodes, offset + mid);
        nodes[index].children = Children::Branch(right);
    }
}

#[derive(Clone, Copy)]
struct Box3 {
    min: Point,
    max: Point,
}

impl Box3 {
    fn union(self, other: Self) -> Self {
        Self {
            min: std::array::from_fn(|i| self.min[i].min(other.min[i])),
            max: std::array::from_fn(|i| self.max[i].max(other.max[i])),
        }
    }
    fn contains(self, point: Point) -> bool {
        (0..3).all(|i| point[i] >= self.min[i] && point[i] <= self.max[i])
    }
}

struct Node {
    bounds: Box3,
    start: f64,
    children: Children,
}

#[derive(Clone, Copy)]
enum Children {
    Leaf(usize, usize),
    Branch(usize),
}

#[derive(Clone, Copy)]
struct Turn {
    from: Pose,
    to: Pose,
    vector: Point,
    angle: f64,
    start: f64,
    end: f64,
}

impl Turn {
    fn new(m: &PoseMove) -> Self {
        let from = Pose {
            axis: normalize(m.from.axis).unwrap_or(m.from.axis),
            ..m.from
        };
        let to = Pose {
            axis: normalize(m.to.axis).unwrap_or(m.to.axis),
            ..m.to
        };
        let cross = cross(from.axis, to.axis);
        let angle = norm(cross).atan2(dot(from.axis, to.axis));
        Self {
            from,
            to,
            vector: normalize(cross).unwrap_or([0.0; 3]),
            angle,
            start: m.t0,
            end: m.t1,
        }
    }

    fn axis_at(self, f: f64) -> Point {
        if self.angle <= 1e-14 {
            return self.from.axis;
        }
        rotate(self.from.axis, self.vector, self.angle * f)
    }

    fn tip_at(self, f: f64) -> Point {
        add(self.from.tip, scale(sub(self.to.tip, self.from.tip), f))
    }

    fn frozen(self, layer: Layer, a: f64, b: f64) -> Sweep {
        let axis = self.axis_at(a.midpoint(b));
        Sweep::new(
            Pose {
                tip: self.tip_at(a),
                axis,
            },
            Pose {
                tip: self.tip_at(b),
                axis,
            },
            axis,
            layer,
        )
    }
}

struct Envelope {
    turn: Turn,
    layer: Layer,
    frozen: Sweep,
    bounds: Box3,
    reach: f64,
    inset: f64,
}

impl Envelope {
    fn new(turn: Turn, layer: Layer) -> Self {
        let reach = layer
            .low
            .abs()
            .max(layer.high.abs())
            .hypot(layer.max_radius);
        let inset = 8e-9 * reach.max(1.0)
            + 64.0
                * f64::EPSILON
                * turn
                    .from
                    .tip
                    .into_iter()
                    .chain(turn.to.tip)
                    .map(f64::abs)
                    .fold(0.0, f64::max);
        let frozen = turn.frozen(layer, 0.0, 1.0);
        let pad = 0.5 * reach * turn.angle + inset;
        let bounds = Box3 {
            min: frozen.min.map(|x| x - pad),
            max: frozen.max.map(|x| x + pad),
        };
        Self {
            turn,
            layer,
            frozen,
            bounds,
            reach,
            inset,
        }
    }

    fn covers(&self, p: Point, time: f64) -> bool {
        if time <= self.turn.start || !self.bounds.contains(p) {
            return false;
        }
        let until = if time >= self.turn.end {
            1.0
        } else {
            (time - self.turn.start) / (self.turn.end - self.turn.start)
        };
        if self.turn.angle <= 1e-14 {
            return self.frozen.covers_point(p, until, -self.inset);
        }
        let mut budget = 96;
        self.rotating(p, 0.0, until, &mut budget)
    }

    fn rotating(&self, point: Point, a: f64, b: f64, budget: &mut usize) -> bool {
        // An inconclusive search keeps material. This also bounds worst-case
        // work when motion stays close to a tangent for a whole interval.
        if *budget == 0 {
            return false;
        }
        *budget -= 1;
        let sweep = self.turn.frozen(self.layer, a, b);
        // Transforming an in-range point between the moving frame and the
        // midpoint frame displaces it by at most reach × relative angle.
        let error = (self.reach + self.inset) * self.turn.angle * (b - a) * 0.5;
        if !sweep.covers_point(point, 1.0, error - self.inset) {
            return false;
        }
        if sweep.covers_point(point, 1.0, -error - self.inset) {
            return true;
        }
        if error < 0.125 * self.inset || a.midpoint(b) == a || a.midpoint(b) == b {
            return false;
        }
        let mid = a.midpoint(b);
        self.rotating(point, a, mid, budget) || self.rotating(point, mid, b, budget)
    }
}
