//! Unprojected point queries into the commanded, time-ordered sweep history.
use super::{Grid, MotionBlock, PlanningStock, PoseMove};
use crate::{
    sweep::Sweep,
    tool::{Component, Layer, Radius},
};
use chipwise_geom::array::{Point, Pose, add, cross, dot, norm, normalize, rotate, scale, sub};
use sha2::{Digest, Sha256};

fn lateral_cut(motion: &PoseMove) -> bool {
    if motion.rapid || motion.from.axis != motion.to.axis {
        return false;
    }
    let roundoff = 64.0
        * f64::EPSILON
        * motion
            .from
            .tip
            .into_iter()
            .chain(motion.to.tip)
            .map(f64::abs)
            .fold(1.0, f64::max);
    // Axial hole cuts are still represented by the stock grid. This index
    // supplies continuous clearance evidence for prior lateral cuts.
    norm(cross(sub(motion.to.tip, motion.from.tip), motion.from.axis)) > roundoff
}

impl MotionBlock {
    fn cutting_envelopes(&self, grid: Grid) -> impl Iterator<Item = Envelope> + '_ {
        self.cutting_inset_mm.into_iter().flat_map(move |inset| {
            self.moves
                .iter()
                .filter(|motion| lateral_cut(motion))
                .flat_map(move |motion| {
                    let turn = Turn::new(motion);
                    motion
                        .tool
                        .and_then(|id| self.layers.get(&id))
                        .into_iter()
                        .flatten()
                        .filter(move |layer| {
                            layer.component == Component::Cutter
                                && matches!(layer.radius, Radius::Linear { slope: 0.0, .. })
                        })
                        .filter_map(move |&layer| {
                            let mut sweep = Envelope::new(turn, layer);
                            sweep.inset += inset;
                            sweep.intersects_grid(grid).then_some(sweep)
                        })
                })
        })
    }
}

/// The unprojected removal envelopes, indexed for repeated chronological probes.
pub struct EngagementReplay {
    sweeps: Vec<Envelope>,
    nodes: Vec<Node>,
}

impl EngagementReplay {
    pub(super) fn new(stock: &PlanningStock) -> Self {
        Self::from_history(stock, false)
    }

    fn from_history(stock: &PlanningStock, cutting_only: bool) -> Self {
        const MAX_CUT_SWEEPS: usize = 500_000;
        let grid = stock.stock.grid;
        let mut envelopes = Vec::new();
        let mut block = stock.geometry.as_deref();
        while let Some(entry) = block {
            block = entry.previous.as_deref();
            if cutting_only {
                envelopes.extend(
                    entry
                        .cutting_envelopes(grid)
                        .take(MAX_CUT_SWEEPS - envelopes.len()),
                );
                if envelopes.len() == MAX_CUT_SWEEPS {
                    break;
                }
                continue;
            }
            for motion in &entry.moves {
                if let Some(layers) = motion.tool.and_then(|id| entry.layers.get(&id)) {
                    let turn = Turn::new(motion);
                    for &layer in layers {
                        let sweep = Envelope::new(turn, layer);
                        if sweep.intersects_grid(grid) {
                            envelopes.push(sweep);
                        }
                    }
                }
            }
        }
        let mut nodes = Vec::new();
        if !envelopes.is_empty() {
            Self::build(&mut envelopes, &mut nodes, 0, !cutting_only);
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

    fn build(sweeps: &mut [Envelope], nodes: &mut Vec<Node>, offset: usize, timed: bool) {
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
            let by_location = at(a).total_cmp(&at(b));
            if timed {
                by_location.then(a.turn.start.total_cmp(&b.turn.start))
            } else {
                by_location
            }
        });
        let (lo, hi) = sweeps.split_at_mut(mid);
        Self::build(lo, nodes, offset, timed);
        let right = nodes.len();
        Self::build(hi, nodes, offset + mid, timed);
        nodes[index].children = Children::Branch(right);
    }
}

impl PlanningStock {
    /// Identity of the ordered lateral cutting evidence. Pair this with the
    /// material fingerprint when a query can use both sources of evidence.
    pub fn cutting_fingerprint(&self) -> [u8; 32] {
        let grid = self.stock.grid;
        let mut pending = Vec::new();
        let mut fingerprint = [0; 32];
        let mut block = self.geometry.as_deref();
        while let Some(entry) = block {
            if let Some(known) = entry.cutting_fingerprint.get() {
                fingerprint = *known;
                break;
            }
            pending.push(entry);
            block = entry.previous.as_deref();
        }
        for entry in pending.into_iter().rev() {
            fingerprint = *entry.cutting_fingerprint.get_or_init(|| {
                let mut cuts = entry.cutting_envelopes(grid).peekable();
                if cuts.peek().is_none() {
                    return fingerprint;
                }
                let mut hash = Sha256::new();
                hash.update(fingerprint);
                for cut in cuts {
                    cut.hash_cutting_geometry(&mut hash);
                }
                hash.finalize().into()
            });
        }
        fingerprint
    }
}

/// A bounded index of interior cutting sweeps from a committed stock prefix.
pub struct CuttingReplay(EngagementReplay);

impl CuttingReplay {
    pub(super) fn new(stock: &PlanningStock) -> Self {
        Self(EngagementReplay::from_history(stock, true))
    }

    /// Prove the whole closed box belongs to one prior cutting sweep.
    /// Each indexed sweep is a convex cylinder translated along a segment.
    /// The entire box is inside it if every corner passes the inset test.
    pub fn covers_box(&self, min: Point, max: Point) -> bool {
        if self.0.nodes.is_empty()
            || !(0..3).all(|i| min[i].is_finite() && max[i].is_finite() && min[i] <= max[i])
        {
            return false;
        }
        let corners: [Point; 8] = std::array::from_fn(|corner| {
            std::array::from_fn(|axis| {
                if corner & (1 << axis) == 0 {
                    min[axis]
                } else {
                    max[axis]
                }
            })
        });
        self.query_hull(0, Box3 { min, max }, &corners, &mut 1_024)
    }

    /// Prove the convex hull of `corners` belongs to one prior cutting
    /// sweep, as [Self::covers_box] does for a box, such as a prism
    /// standing on a tilted plane.
    pub fn covers_hull(&self, corners: &[Point]) -> bool {
        if self.0.nodes.is_empty()
            || corners.is_empty()
            || !corners.iter().flatten().all(|v| v.is_finite())
        {
            return false;
        }
        let bounds = corners[1..].iter().fold(
            Box3 {
                min: corners[0],
                max: corners[0],
            },
            |bounds, &corner| {
                bounds.union(Box3 {
                    min: corner,
                    max: corner,
                })
            },
        );
        self.query_hull(0, bounds, corners, &mut 1_024)
    }

    fn query_hull(
        &self,
        index: usize,
        bounds: Box3,
        corners: &[Point],
        remaining: &mut usize,
    ) -> bool {
        if *remaining == 0 {
            return false;
        }
        *remaining -= 1;
        let node = &self.0.nodes[index];
        node.bounds.contains_box(bounds)
            && match node.children {
                Children::Leaf(first, last) => self.0.sweeps[first..last].iter().any(|sweep| {
                    sweep.bounds.contains_box(bounds)
                        && corners
                            .iter()
                            .all(|&corner| sweep.frozen.covers_point(corner, 1.0, -sweep.inset))
                }),
                Children::Branch(right) => {
                    self.query_hull(index + 1, bounds, corners, remaining)
                        || self.query_hull(right, bounds, corners, remaining)
                }
            }
    }

    /// Prove the segment from `point` up `height` along `axis` lies inside
    /// one prior cut whose tool axis is `axis`, at or above that cut's tip.
    ///
    /// Only the cut's side and top are eroded by its inset. The inset holds
    /// the chord and profile allowances, which move only the side of a
    /// fixed-axis cut's cylinder, and the posting allowance. Posting moves
    /// the plane of the flat end by at most half the output step; `point`
    /// must stand that far above the plane it asks about. Then the floor a
    /// cut leaves at its tip proves itself.
    pub fn covers_column(&self, point: Point, axis: Point, height: f64) -> bool {
        let top = add(point, scale(axis, height));
        if self.0.nodes.is_empty()
            || !(height.is_finite() && height >= 0.0)
            || !point.into_iter().chain(top).all(f64::is_finite)
        {
            return false;
        }
        let bounds = Box3 {
            min: std::array::from_fn(|i| point[i].min(top[i])),
            max: std::array::from_fn(|i| point[i].max(top[i])),
        };
        self.query_column(0, bounds, [point, top], axis, &mut 1_024)
    }

    fn query_column(
        &self,
        index: usize,
        bounds: Box3,
        [bottom, top]: [Point; 2],
        axis: Point,
        remaining: &mut usize,
    ) -> bool {
        if *remaining == 0 {
            return false;
        }
        *remaining -= 1;
        let node = &self.0.nodes[index];
        node.bounds.contains_box(bounds)
            && match node.children {
                Children::Leaf(first, last) => self.0.sweeps[first..last].iter().any(|sweep| {
                    let along = sweep.turn.from.axis;
                    // A cut tilted off the axis by this much moves its end
                    // face by under a nanometre at a 100 mm reach.
                    sweep.bounds.contains_box(bounds)
                        && sweep.turn.angle <= 1e-14
                        && dot(along, axis) > 0.0
                        && norm(cross(along, axis)) <= 1e-11
                        && sweep.frozen.covers_point(
                            add(bottom, scale(along, sweep.inset)),
                            1.0,
                            -sweep.inset,
                        )
                        && sweep.frozen.covers_point(top, 1.0, -sweep.inset)
                }),
                Children::Branch(right) => {
                    self.query_column(index + 1, bounds, [bottom, top], axis, remaining)
                        || self.query_column(right, bounds, [bottom, top], axis, remaining)
                }
            }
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

    fn contains_box(self, bounds: Self) -> bool {
        self.contains(bounds.min) && self.contains(bounds.max)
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

    fn intersects_grid(&self, grid: Grid) -> bool {
        (0..3).all(|i| self.bounds.min[i] <= grid.max[i] && self.bounds.max[i] >= grid.min[i])
    }

    fn hash_cutting_geometry(&self, hash: &mut Sha256) {
        let Radius::Linear { at_low, .. } = self.layer.radius else {
            unreachable!("cutting evidence contains cylindrical layers only");
        };
        for value in self
            .turn
            .from
            .tip
            .into_iter()
            .chain(self.turn.to.tip)
            .chain(self.turn.from.axis)
            .chain([
                self.layer.low,
                self.layer.high,
                at_low,
                self.layer.max_radius,
                self.inset,
            ])
        {
            hash.update(value.to_le_bytes());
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
