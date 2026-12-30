//! Interior-disjoint closed tiles. Only complete sibling pairs replace a
//! parent. The queue always bounds everything that can still affect the
//! requested metric, including when the next split exhausts the budget.

use super::{Bounds, Class, Interval, Metric, Presence, Query, Reason, Stop, Units, dimension};
use std::cmp::Ordering;
use std::collections::BinaryHeap;

#[derive(Clone, Copy)]
struct Tile {
    bounds: Bounds,
    priority: f64,
    size: Interval,
    depth: usize,
}
impl PartialEq for Tile {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Tile {}
impl Ord for Tile {
    fn cmp(&self, other: &Self) -> Ordering {
        self.priority
            .total_cmp(&other.priority)
            .then_with(|| self.size.high.total_cmp(&other.size.high))
            .then_with(|| other.depth.cmp(&self.depth))
    }
}
impl PartialOrd for Tile {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn size(bounds: Bounds) -> Result<Interval, Stop> {
    let mut measure = Interval::exact(1.);
    for (lo, hi) in bounds.min.into_iter().zip(bounds.max) {
        if hi > lo {
            measure = measure * (Interval::exact(hi) - Interval::exact(lo));
        }
    }
    measure.low = measure.low.max(0.);
    measure.finite()
}

impl Tile {
    fn new(bounds: Bounds, depth: usize, metric: Metric<'_>, axis: usize) -> Result<Self, Stop> {
        let size = size(bounds)?;
        let priority = match metric {
            Metric::Attached { .. } => -bounds.min[axis],
            Metric::Maximum { .. } => bounds.max[axis],
            _ => size.high,
        };
        Ok(Self {
            bounds,
            priority,
            size,
            depth,
        })
    }

    fn split(self, axis: usize) -> Option<[Bounds; 2]> {
        let mut left = self.bounds;
        let mut right = left;
        let middle = left.min[axis].midpoint(left.max[axis]);
        if left.min[axis] < middle && middle < left.max[axis] {
            left.max[axis] = middle;
            right.min[axis] = middle;
            Some([left, right])
        } else {
            None
        }
    }
}

struct Frontier<'a> {
    metric: Metric<'a>,
    axis: usize,
    queue: BinaryHeap<Tile>,
    amount: Interval,
    // An unresolved leaf may be terminal due to precision. It continues
    // to bound both the earliest exit and the latest possible maximum.
    terminal: Option<f64>,
}

impl Frontier<'_> {
    fn fit(&mut self, q: &mut Query<'_, '_>) -> Result<(), Stop> {
        if self.queue.len() == self.queue.capacity() {
            // The old and replacement buffers may coexist during growth.
            let old = self.queue.capacity();
            let n = old.clamp(2, 1024);
            q.budget.reserve((old + n) * size_of::<Tile>())?;
            self.queue
                .try_reserve_exact(n)
                .map_err(|_| Stop::Unknown(Reason::Memory))?;
            q.budget.release(old * size_of::<Tile>());
        }
        Ok(())
    }

    fn update(&self, q: &mut Query<'_, '_>) -> Result<bool, Stop> {
        let out = &mut q.result;
        let start = q.domain.local.min[self.axis];
        let end = q.domain.local.max[self.axis];
        let complete = self.queue.is_empty() && self.terminal.is_none();
        if complete {
            if out.solid.is_none() {
                out.any = Presence::Clear;
            }
            if out.air.is_none() {
                out.all = Some(true);
            }
        }
        out.achieved = match self.metric {
            Metric::Any => out.any != Presence::Unknown,
            Metric::All => out.all.is_some(),
            Metric::Measure { width } => {
                let mut interval = self.amount;
                if out.any == Presence::Clear {
                    interval = Interval::exact(0.);
                } else if out.all == Some(true) {
                    interval = size(q.domain.local)?;
                }
                out.interval = Some(interval);
                interval.width() <= width
            }
            Metric::Maximum { width, .. } => {
                if let Some(witness) = out.solid {
                    let low = witness.local[self.axis];
                    let high = self
                        .queue
                        .peek()
                        .map_or(low, |t| t.priority)
                        .max(self.terminal.unwrap_or(low))
                        .max(low);
                    let interval = Interval { low, high };
                    out.interval = Some(interval);
                    interval.width() <= width
                } else {
                    out.any == Presence::Clear
                }
            }
            Metric::Attached { width } => {
                let high = out.air.map_or(end, |w| w.local[self.axis]);
                let low = self
                    .queue
                    .peek()
                    .map_or(high, |t| t.bounds.min[self.axis])
                    .min(self.terminal.map_or(high, |p| -p))
                    .min(high);
                let mut interval = (Interval { low, high } - Interval::exact(start)).finite()?;
                interval.low = interval.low.max(0.);
                out.interval = Some(interval);
                out.censored = out.air.is_none();
                interval.width() <= width
            }
            Metric::Peak { .. } => unreachable!(),
        };
        if complete && !out.achieved {
            out.reason = Some(Reason::Precision);
        }
        Ok(out.achieved || self.queue.is_empty())
    }

    fn observe(&self, q: &mut Query<'_, '_>, bounds: Bounds, class: Class) -> Result<(), Stop> {
        let solid = class == Class::Solid;
        let best = if solid { bounds.max } else { bounds.min };
        let current = if solid { q.result.solid } else { q.result.air };
        let replace = current.is_none_or(|w| match self.metric {
            Metric::Maximum { .. } if solid => best[self.axis] > w.local[self.axis],
            Metric::Attached { .. } if !solid => best[self.axis] < w.local[self.axis],
            _ => false,
        });
        if replace && matches!(class, Class::Solid | Class::Air) {
            q.result.witness(q.domain, best, solid)?;
        }
        Ok(())
    }

    // A high-priority boundary can be unresolved across its entire
    // face. Search towards it from an existing witness, retaining only
    // strictly solid points. This never lowers the global upper bound,
    // even if another component lies beyond a gap.
    fn raise_witness(&self, q: &mut Query<'_, '_>) -> Result<(), Stop> {
        let Metric::Maximum { width, .. } = self.metric else {
            return Ok(());
        };
        let Some(witness) = q.result.solid else {
            return Ok(());
        };
        let mut p = witness.local;
        let mut lo = p[self.axis];
        let mut hi = self.queue.peek().map_or(lo, |t| t.priority);
        for _ in 0..64 {
            let x = lo.midpoint(hi);
            if !(lo < x && x < hi) || hi - lo <= width * 0.25 {
                break;
            }
            p[self.axis] = x;
            let sample = Bounds::point(p);
            let class = q.classify(sample)?;
            self.observe(q, sample, class)?;
            if class == Class::Solid {
                lo = x;
            } else {
                hi = x;
            }
        }
        Ok(())
    }

    fn account(&mut self, q: &mut Query<'_, '_>, tile: Tile, class: Class) -> Result<(), Stop> {
        if let Class::Unknown(reason) = class {
            q.result.reason = Some(reason);
            // A whole unresolved side band stays in the interval. No
            // strict result is inferred, including at tangency.
            if reason == Reason::Precision {
                self.terminal = Some(self.terminal.unwrap_or(tile.priority).max(tile.priority));
            } else {
                self.queue.push(tile);
            }
        } else {
            self.observe(q, tile.bounds, class)?;
            if matches!(self.metric, Metric::Measure { .. }) {
                match class {
                    Class::Solid => {
                        self.amount.low = (self.amount.low + tile.size.low).next_down().max(0.);
                    }
                    Class::Air => {
                        self.amount.high = (self.amount.high - tile.size.low).next_up();
                    }
                    Class::Unknown(_) => unreachable!(),
                }
            }
        }
        Ok(())
    }

    fn split(&mut self, q: &mut Query<'_, '_>, tile: Tile) -> Result<(), Stop> {
        let mut axes = [0, 1, 2];
        let extent = |axis: usize| tile.bounds.max[axis] - tile.bounds.min[axis];
        axes.sort_unstable_by(|&a, &b| extent(b).total_cmp(&extent(a)));
        // Try the longest side first. A thin boundary often runs through a
        // box parallel to it. Prefer a split which settles at least one half.
        let mut preferred = None;
        let small =
            matches!(self.metric, Metric::Attached { width } if tile.size.high <= width * 0.25);
        if !small && tile.depth < 72 {
            for axis in axes {
                if let Some([a, b]) = tile.split(axis) {
                    let pair = [(a, q.classify(a)?), (b, q.classify(b)?)];
                    if pair
                        .iter()
                        .any(|(_, class)| !matches!(class, Class::Unknown(_)))
                    {
                        preferred = Some(pair);
                        break;
                    }
                    preferred.get_or_insert(pair);
                }
            }
        }
        let Some(pair) = preferred else {
            self.queue.pop();
            self.terminal = Some(self.terminal.unwrap_or(tile.priority).max(tile.priority));
            q.result.reason = Some(Reason::Precision);
            return Ok(());
        };
        self.fit(q)?;
        self.queue.pop();
        for (bounds, class) in pair {
            let child = Tile::new(bounds, tile.depth + 1, self.metric, self.axis)?;
            self.account(q, child, class)?;
        }
        Ok(())
    }
}

impl Query<'_, '_> {
    pub(super) fn region(&mut self, metric: Metric<'_>) -> Result<(), Stop> {
        let bounds = self.domain.local;
        let dim = dimension(bounds);
        self.result.units = match metric {
            Metric::Measure { .. } => Some(match dim {
                1 => Units::Mm,
                2 => Units::Mm2,
                _ => Units::Mm3,
            }),
            Metric::Attached { .. } | Metric::Maximum { .. } => Some(Units::Mm),
            _ => None,
        };
        let axis = match metric {
            Metric::Maximum { axis, .. } => axis,
            Metric::Attached { .. } => {
                let anchor = bounds.min;
                match self.classify(Bounds {
                    min: anchor,
                    max: anchor,
                })? {
                    Class::Solid => self.result.witness(self.domain, anchor, true)?,
                    Class::Air => {
                        self.result.witness(self.domain, anchor, false)?;
                        self.result.achieved = true;
                        return Ok(());
                    }
                    Class::Unknown(reason) => {
                        self.result.reason = Some(reason);
                        return Ok(());
                    }
                }
                (0..3)
                    .find(|&i| bounds.min[i] < bounds.max[i])
                    .ok_or(Stop::Invalid)?
            }
            _ => 0,
        };
        let root = Tile::new(bounds, 0, metric, axis)?;
        let mut state = Frontier {
            metric,
            axis,
            queue: BinaryHeap::new(),
            amount: Interval {
                low: 0.,
                high: root.size.high,
            },
            terminal: None,
        };
        let class = self.classify(bounds)?;
        if matches!(class, Class::Unknown(_)) {
            state.fit(self)?;
        }
        state.account(self, root, class)?;
        let mut last_raised = None;
        while !state.update(self)? {
            let tile = *state.queue.peek().unwrap();
            if dimension(tile.bounds) == 0 {
                break;
            }
            // A strict point can settle existence, disprove fullness or
            // tighten an extremum, but never contributes to the measure.
            if !matches!(metric, Metric::Measure { .. }) {
                let b = tile.bounds;
                let point = std::array::from_fn(|i| b.min[i].midpoint(b.max[i]));
                let sample = Bounds {
                    min: point,
                    max: point,
                };
                let class = self.classify(sample)?;
                state.observe(self, sample, class)?;
                if state.update(self)? {
                    break;
                }
            }
            if matches!(metric, Metric::Maximum { .. }) && last_raised != self.result.solid {
                state.raise_witness(self)?;
                last_raised = self.result.solid;
                if state.update(self)? {
                    break;
                }
            }
            state.split(self, tile)?;
        }
        Ok(())
    }
}
