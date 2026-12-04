//! Centreline bounds for the continuous proof's refined bands.
use std::ops::Range;

use super::{Index, Point, Stock, Sweep};

pub(super) struct SweepTree {
    sweeps: Vec<IndexedSweep>,
    nodes: Vec<Node>,
    bins: [[i64; 2]; 2],
}

struct IndexedSweep {
    sweep: Sweep,
    bins: Option<[[i64; 2]; 2]>,
}

struct Node {
    low: Point,
    high: Point,
    range: Range<usize>,
    children: Option<[usize; 2]>,
}

impl SweepTree {
    pub(super) fn new(stock: &Stock, chord: Sweep) -> Self {
        let radius = stock.section.radius;
        let roundoff = stock.section.roundoff;
        // Every probe centre is at most R from the chord. A quarter-rim
        // sector and the R/64 travel band add less than another R.
        let pad = 2.0 * radius + 4.0 * roundoff;
        let end = super::add(chord.a, chord.heading);
        let [low, high] = [
            std::array::from_fn(|i| (chord.a[i].min(chord.b[i]).min(end[i]) - pad).next_down()),
            std::array::from_fn(|i| (chord.a[i].max(chord.b[i]).max(end[i]) + pad).next_up()),
        ]
        .map(|p| Index::cell(p, radius));
        let prefix = &*stock.prefix;
        let mut ids: Vec<_> = (low[1]..=high[1])
            .flat_map(|y| (low[0]..=high[0]).filter_map(move |x| prefix.bins.get(&[x, y])))
            .flatten()
            .copied()
            .collect();
        ids.sort_unstable();
        ids.dedup();
        let mut tree = Self {
            sweeps: ids
                .into_iter()
                .map(|i| {
                    let sweep = prefix.sweeps[i];
                    let bins = sweep
                        .bounds(radius + roundoff)
                        .map(|p| Index::cell(p, radius));
                    IndexedSweep {
                        sweep,
                        bins: Some(bins),
                    }
                })
                .chain(
                    stock
                        .pending
                        .iter()
                        .copied()
                        .map(|sweep| IndexedSweep { sweep, bins: None }),
                )
                .collect(),
            nodes: Vec::new(),
            bins: [low, high],
        };
        if !tree.sweeps.is_empty() {
            tree.split(0..tree.sweeps.len());
        }
        tree
    }

    fn split(&mut self, range: Range<usize>) -> usize {
        let sweeps = &mut self.sweeps[range.clone()];
        let mut low = [f64::INFINITY; 2];
        let mut high = [f64::NEG_INFINITY; 2];
        for entry in sweeps.iter() {
            let [a, b] = entry.sweep.bounds(0.0);
            low = std::array::from_fn(|i| low[i].min(a[i]));
            high = std::array::from_fn(|i| high[i].max(b[i]));
        }
        let index = self.nodes.len();
        self.nodes.push(Node {
            low,
            high,
            range: range.clone(),
            children: None,
        });
        const LEAF_SWEEPS: usize = 8;
        if range.len() > LEAF_SWEEPS {
            let axis = usize::from(high[1] - low[1] > high[0] - low[0]);
            let half = range.len() / 2;
            sweeps.select_nth_unstable_by(half, |a, b| {
                (a.sweep.a[axis] + a.sweep.b[axis]).total_cmp(&(b.sweep.a[axis] + b.sweep.b[axis]))
            });
            let middle = range.start + half;
            let first = self.split(range.start..middle);
            let second = self.split(middle..range.end);
            self.nodes[index].children = Some([first, second]);
        }
        index
    }

    pub(super) fn covers_bins(&self, [lo, hi]: [[i64; 2]; 2]) -> bool {
        (0..2).all(|axis| self.bins[0][axis] <= lo[axis] && hi[axis] <= self.bins[1][axis])
    }

    pub(super) fn any(
        &self,
        point: Point,
        reach: f64,
        bins: [[i64; 2]; 2],
        mut test: impl FnMut(Sweep) -> bool,
    ) -> bool {
        !self.nodes.is_empty() && self.visit(0, point, reach, bins, &mut test)
    }

    fn visit(
        &self,
        index: usize,
        p: Point,
        reach: f64,
        bins: [[i64; 2]; 2],
        test: &mut impl FnMut(Sweep) -> bool,
    ) -> bool {
        let node = &self.nodes[index];
        if (0..2).any(|i| {
            let scale = node.low[i].abs().max(node.high[i].abs()).max(p[i].abs());
            let padded = reach + 64.0 * f64::EPSILON * scale;
            node.low[i] - p[i] > padded || p[i] - node.high[i] > padded
        }) {
            return false;
        }
        if let Some([a, b]) = node.children {
            return self.visit(a, p, reach, bins, test) || self.visit(b, p, reach, bins, test);
        }
        self.sweeps[node.range.clone()].iter().any(|entry| {
            // Retain the original bin membership test for historical sweeps.
            // Pending sweeps were already independent of bins.
            entry.bins.is_none_or(|[lo, hi]| {
                (0..2).all(|axis| lo[axis] <= bins[1][axis] && bins[0][axis] <= hi[axis])
            }) && test(entry.sweep)
        })
    }
}
