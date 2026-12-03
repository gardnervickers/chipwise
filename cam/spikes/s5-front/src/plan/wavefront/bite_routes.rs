//! Travel on the exact swept edges of one committed pass and its bites.

use crate::section::Point;

use super::super::geometry::distance;

struct Node {
    point: Point,
    tangent: Point,
    parent: usize,
    edge_length: f64,
}

/// Each new swept station attaches to its predecessor. Keeping a tree
/// retains the exact cut vertices even when distinct branches cross.
pub(super) struct Tree {
    nodes: Vec<Node>,
}

impl Tree {
    pub(super) fn new(point: Point, tangent: Point) -> Self {
        Self {
            nodes: vec![Node {
                point,
                tangent,
                parent: 0,
                edge_length: 0.0,
            }],
        }
    }

    pub(super) fn len(&self) -> usize {
        self.nodes.len()
    }

    /// The caller supplies a valid node ID and an already certified swept edge.
    pub(super) fn push(&mut self, parent: usize, point: Point, tangent: Point) -> usize {
        let index = self.nodes.len();
        self.nodes.push(Node {
            point,
            tangent,
            parent,
            edge_length: distance(self.nodes[parent].point, point),
        });
        index
    }

    pub(super) fn point(&self, id: usize) -> Point {
        self.nodes[id].point
    }

    pub(super) fn tangent(&self, id: usize) -> Point {
        self.nodes[id].tangent
    }

    pub(super) fn distances(&self, source: usize) -> Vec<f64> {
        let mut distance = vec![f64::INFINITY; self.nodes.len()];
        let mut current = source;
        distance[current] = 0.0;
        while current != 0 {
            let node = &self.nodes[current];
            distance[node.parent] = distance[current] + node.edge_length;
            current = node.parent;
        }
        // Parents were created before their children. The initialized
        // ancestor distances also preserve exact routes up from the source.
        for (index, node) in self.nodes.iter().enumerate().skip(1) {
            distance[index] = distance[index].min(distance[node.parent] + node.edge_length);
        }
        distance
    }

    /// Return graph vertices strictly after the start, through the destination.
    pub(super) fn route(&self, mut from: usize, mut to: usize) -> Vec<Point> {
        let mut reverse = Vec::new();
        let mut forward = Vec::new();
        while from != to {
            // Walking the newer station first preserves the common ancestor
            // without any coordinate test or substitution at a crossing.
            if from > to {
                from = self.nodes[from].parent;
                reverse.push(self.point(from));
            } else {
                forward.push(self.point(to));
                to = self.nodes[to].parent;
            }
        }
        reverse.extend(forward.into_iter().rev());
        reverse
    }
}
