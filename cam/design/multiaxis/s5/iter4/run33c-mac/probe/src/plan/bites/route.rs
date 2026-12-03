//! Scratch phase-one floor routing. No axial moves are allowed here.

use std::collections::{BTreeMap, VecDeque};

use crate::{
    clearance::ClearedColumns,
    eval::{SectionTravelStock, TravelDomain},
    section::{MoveKind, PathPoint, Point},
};

// This file lives under plan/bites in the scratch crate.
use super::super::{
    geometry::distance,
    link::stock_route::{Router, Search},
};

const EPS: f64 = 1e-8;
const MAX_BRIDGE_CANDIDATES: usize = 96;
const MAX_ANCHORS: usize = 4;

#[derive(Clone, Copy, Debug, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RouteRefusal {
    CentreOrProtected,
    NoCertifiedRoute,
    SearchBudget,
}

pub(super) fn terminal_floor(path: &[PathPoint], depth: f64) -> Option<PathPoint> {
    let mut tail = path.iter().rev();
    let last = *tail.next()?;
    if (last.z_chart_depth - depth).abs() <= EPS {
        return Some(last);
    }
    // Remove only a terminal vertical park. A later lateral park or a
    // distinct entry pose is not a basis for silently teleporting to floor.
    let before = *tail.next()?;
    (last.kind == MoveKind::Retract
        && before.xy() == last.xy()
        && (before.z_chart_depth - depth).abs() <= EPS
        && last.z_chart_depth > before.z_chart_depth)
        .then_some(before)
}

/// This overload checks the exact reversed chord against the committed index
/// and the full-height axial witness. Supply a and b in original cut order.
pub(super) fn exact_retrace(
    stock: &ClearedColumns,
    section: &SectionTravelStock,
    domain: &TravelDomain,
    a: PathPoint,
    b: PathPoint,
) -> bool {
    b.kind.is_cut_pass()
        && a.z_chart_depth == b.z_chart_depth
        && stock.retraces_cut(b.xy(), a.xy(), b.z_chart_depth)
        && full_height_cut(stock, section, domain, a, b)
}

fn full_height_cut(
    stock: &ClearedColumns,
    section: &SectionTravelStock,
    domain: &TravelDomain,
    a: PathPoint,
    b: PathPoint,
) -> bool {
    domain.legal(a.xy(), b.xy())
        && stock.station_on_full_sweep(a, b, a.xy(), b.z_chart_depth)
        && stock.station_on_full_sweep(a, b, b.xy(), b.z_chart_depth)
        && section.fed_travel_clear_at_true_radius(a.xy(), b.xy())
}

#[derive(Clone, Copy)]
enum Proof {
    // Exact stored vertex pairs from the frozen path. Caller stamped the
    // complete prefix into stock before constructing this graph.
    Cut(PathPoint, PathPoint),
    Travel,
}

struct Edge {
    vertices: [usize; 2],
    proof: Proof,
    checked: Option<(usize, bool)>,
}

#[derive(Default)]
struct Node {
    point: Point,
    edges: Vec<usize>,
}

pub(super) struct RouteGraph {
    nodes: Vec<Node>,
    by_point: BTreeMap<[u64; 2], usize>,
    edges: Vec<Edge>,
    depth: f64,
    radius: f64,
}

fn key(p: Point) -> [u64; 2] {
    p.map(|v| if v == 0.0 { 0 } else { v.to_bits() })
}

struct Checks<'a> {
    stock: &'a ClearedColumns,
    section: &'a SectionTravelStock,
    domain: &'a TravelDomain,
    depth: f64,
}

impl Checks<'_> {
    fn strict(&self, a: Point, b: Point) -> bool {
        self.domain.legal(a, b)
            && self.section.clear(a, b)
            && self.stock.clear_link(a, b, self.depth)
    }

    fn travel(&self, a: Point, b: Point) -> bool {
        self.strict(a, b)
            || (self.domain.legal(a, b)
                && self.section.fed_travel_clear_at_true_radius(a, b)
                && self.stock.clear_fed_strip(a, b, self.depth))
    }
}

struct Reach {
    origin: usize,
    parent: Vec<Option<usize>>,
    nodes: Vec<usize>,
}

impl Reach {
    // From the root to a node, excluding the root.
    fn path(&self, graph: &RouteGraph, mut last: usize) -> Vec<Point> {
        let mut route = Vec::new();
        while last != self.origin {
            route.push(graph.nodes[last].point);
            let Some(parent) = self.parent[last] else {
                break;
            };
            last = parent;
        }
        route.reverse();
        route
    }
}

impl RouteGraph {
    // Full-height proof is deferred until an edge is needed. Do not include
    // native entry or any chord that traverses a different floor.
    pub(super) fn new(path: &[PathPoint], depth: f64, radius: f64) -> Self {
        let mut graph = Self {
            nodes: Vec::new(),
            by_point: BTreeMap::new(),
            edges: Vec::new(),
            depth,
            radius,
        };
        for pair in path.windows(2) {
            let [a, b] = [pair[0], pair[1]];
            if a.z_chart_depth != depth || b.z_chart_depth != depth || a.xy() == b.xy() {
                continue;
            }
            let proof = if b.kind.is_cut_pass() {
                Proof::Cut(a, b)
            } else if matches!(b.kind, MoveKind::Link | MoveKind::Lead | MoveKind::Rapid) {
                Proof::Travel
            } else {
                continue;
            };
            let a = graph.node(a.xy());
            let b = graph.node(b.xy());
            graph.add_edge(a, b, proof, None);
        }
        graph
    }

    fn node(&mut self, point: Point) -> usize {
        *self.by_point.entry(key(point)).or_insert_with(|| {
            let id = self.nodes.len();
            self.nodes.push(Node {
                point,
                edges: Vec::new(),
            });
            id
        })
    }

    fn add_edge(&mut self, a: usize, b: usize, proof: Proof, checked: Option<(usize, bool)>) {
        if a != b {
            let id = self.edges.len();
            self.edges.push(Edge {
                vertices: [a, b],
                proof,
                checked,
            });
            self.nodes[a].edges.push(id);
            self.nodes[b].edges.push(id);
        }
    }

    fn edge_clear(&mut self, edge: usize, checks: &Checks<'_>) -> bool {
        let edge = &mut self.edges[edge];
        let generation = checks.stock.sweep_count();
        if let Some((since, answer)) = edge.checked
            && (answer || since == generation)
        {
            return answer;
        }
        let answer = match edge.proof {
            Proof::Cut(a, b) => full_height_cut(checks.stock, checks.section, checks.domain, a, b),
            Proof::Travel => {
                let [a, b] = edge.vertices.map(|i| self.nodes[i].point);
                checks.travel(a, b)
            }
        };
        edge.checked = Some((generation, answer));
        answer
    }

    fn reach(&mut self, checks: &Checks<'_>, start: usize, target: Option<usize>) -> Reach {
        let mut parent = vec![None; self.nodes.len()];
        let mut nodes = vec![start];
        let mut pending = VecDeque::from([start]);
        parent[start] = Some(start);
        while let Some(vertex) = pending.pop_front() {
            if Some(vertex) == target {
                break;
            }
            for i in 0..self.nodes[vertex].edges.len() {
                let edge = self.nodes[vertex].edges[i];
                let [a, b] = self.edges[edge].vertices;
                let next = if vertex == a { b } else { a };
                if parent[next].is_none() && self.edge_clear(edge, checks) {
                    parent[next] = Some(vertex);
                    nodes.push(next);
                    pending.push_back(next);
                }
            }
        }
        Reach {
            origin: start,
            parent,
            nodes,
        }
    }

    fn route_via(
        &self,
        first: &Reach,
        last: &Reach,
        a: usize,
        b: usize,
        middle: Vec<Point>,
    ) -> Vec<Point> {
        let mut route = first.path(self, a);
        route.extend(middle);
        if b != last.origin {
            route.extend(last.path(self, b).into_iter().rev().skip(1));
            route.push(self.nodes[last.origin].point);
        }
        route
    }

    // For disconnected prior runs, look for short cuts across the cleared
    // swath. Bin one frontier and keep nearest geometric pairs in each
    // adjacent cell pair to avoid an all-pairs capsule query.
    fn bridge_candidates(&self, first: &Reach, last: &Reach) -> Vec<(f64, usize, usize)> {
        let cell = |p: Point| p.map(|v| (v / self.radius).floor() as i64);
        let mut left = BTreeMap::<[i64; 2], Vec<usize>>::new();
        let mut right = BTreeMap::<[i64; 2], Vec<usize>>::new();
        for &i in &first.nodes {
            left.entry(cell(self.nodes[i].point)).or_default().push(i);
        }
        for &i in &last.nodes {
            right.entry(cell(self.nodes[i].point)).or_default().push(i);
        }
        let mut candidates = Vec::new();
        for ([x, y], from) in left {
            for i in x - 2..=x + 2 {
                for j in y - 2..=y + 2 {
                    let Some(to) = right.get(&[i, j]) else {
                        continue;
                    };
                    let mut best: Option<(f64, usize, usize)> = None;
                    for &a in &from {
                        for &b in to {
                            let cost = distance(self.nodes[a].point, self.nodes[b].point);
                            if cost > EPS && best.is_none_or(|v| cost < v.0) {
                                best = Some((cost, a, b));
                            }
                        }
                    }
                    if let Some(pair) = best {
                        candidates.push(pair);
                    }
                }
            }
        }
        candidates
            .sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
        candidates.truncate(MAX_BRIDGE_CANDIDATES);
        candidates
    }

    fn anchors(&self, checks: &Checks<'_>, reach: &Reach, near: Point) -> Vec<usize> {
        let mut candidates = reach.nodes.clone();
        candidates.sort_unstable_by(|&a, &b| {
            distance(self.nodes[a].point, near)
                .total_cmp(&distance(self.nodes[b].point, near))
                .then(a.cmp(&b))
        });
        let mut picked: Vec<usize> = Vec::new();
        for i in candidates {
            let p = self.nodes[i].point;
            if picked
                .iter()
                .any(|&anchor| distance(self.nodes[anchor].point, p) < self.radius / 8.0)
            {
                continue;
            }
            if checks.strict(p, p) {
                picked.push(i);
                if picked.len() == MAX_ANCHORS {
                    break;
                }
            }
        }
        picked
    }

    pub(super) fn route(
        &mut self,
        stock: &ClearedColumns,
        section: &SectionTravelStock,
        domain: &TravelDomain,
        from: Point,
        to: Point,
    ) -> Result<Vec<Point>, RouteRefusal> {
        if !domain.legal(from, from) || !domain.legal(to, to) {
            return Err(RouteRefusal::CentreOrProtected);
        }
        if from == to {
            return Ok(Vec::new());
        }
        let checks = Checks {
            stock,
            section,
            domain,
            depth: self.depth,
        };
        if checks.travel(from, to) {
            return Ok(vec![to]);
        }
        let start = self.node(from);
        let goal = self.node(to);
        let first = self.reach(&checks, start, Some(goal));
        if first.parent[goal].is_some() {
            return Ok(first.path(self, goal));
        }
        let last = self.reach(&checks, goal, None);
        for (_, a, b) in self.bridge_candidates(&first, &last) {
            let [pa, pb] = [self.nodes[a].point, self.nodes[b].point];
            if checks.travel(pa, pb) {
                self.add_edge(a, b, Proof::Travel, Some((stock.sweep_count(), true)));
                return Ok(self.route_via(&first, &last, a, b, vec![pb]));
            }
        }

        let departures = self.anchors(&checks, &first, to);
        let arrivals = self.anchors(&checks, &last, from);
        let mut router = Router::default();
        let mut exhausted = false;
        for a in departures {
            for &b in &arrivals {
                let [pa, pb] = [self.nodes[a].point, self.nodes[b].point];
                match router.search(stock, domain, pa, pb, self.depth, self.radius) {
                    Search::Found(route) => {
                        let mut at = pa;
                        if route.iter().all(|&next| {
                            let clear = checks.strict(at, next);
                            at = next;
                            clear
                        }) {
                            return Ok(self.route_via(&first, &last, a, b, route));
                        }
                    }
                    Search::Budget => exhausted = true,
                    Search::Blocked(_) | Search::Disconnected => {}
                }
            }
        }
        if exhausted {
            Err(RouteRefusal::SearchBudget)
        } else {
            Err(RouteRefusal::NoCertifiedRoute)
        }
    }
}
