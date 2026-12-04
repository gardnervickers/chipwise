//! Exact memo keys for trials sharing the same chronological sweep history.
use std::collections::HashMap;

use super::{Point, Refusal, Sweep};

const MAX_ENTRIES: usize = 65_536;
type CutKey = (usize, [u64; 5]);
type Answer = Result<f64, Refusal>;

#[derive(Default)]
pub(super) struct Memo {
    generation: usize,
    branches: HashMap<(usize, [u64; 4]), usize>,
    cuts: HashMap<CutKey, Answer>,
}

impl Memo {
    fn sync(&mut self, generation: usize) {
        if self.generation != generation {
            self.generation = generation;
            self.branches.clear();
            self.cuts.clear();
        }
    }

    pub(super) fn branch(
        &mut self,
        generation: usize,
        parent: usize,
        sweep: Sweep,
    ) -> Option<usize> {
        self.sync(generation);
        let key = (parent, endpoints(sweep.a, sweep.b));
        let count = self.branches.len();
        if count == MAX_ENTRIES {
            return self.branches.get(&key).copied();
        }
        Some(*self.branches.entry(key).or_insert(count + 1))
    }

    pub(super) fn get(&mut self, generation: usize, key: CutKey) -> Option<Answer> {
        self.sync(generation);
        self.cuts.get(&key).copied()
    }

    pub(super) fn insert(&mut self, generation: usize, key: CutKey, answer: Answer) {
        self.sync(generation);
        if self.cuts.len() < MAX_ENTRIES {
            self.cuts.insert(key, answer);
        }
    }
}

fn endpoints(a: Point, b: Point) -> [u64; 4] {
    [a[0], a[1], b[0], b[1]].map(f64::to_bits)
}

pub(super) fn key(branch: usize, a: Point, b: Point, ceiling: f64) -> CutKey {
    (branch, [a[0], a[1], b[0], b[1], ceiling].map(f64::to_bits))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memo_separates_pending_order_generation_and_ceiling() {
        let mut memo = Memo::default();
        let a = Sweep::new([0.0, 0.0], [1.0, 0.0]);
        let b = Sweep::new([0.0, 1.0], [1.0, 1.0]);
        let a_id = memo.branch(4, 0, a).unwrap();
        assert_eq!(memo.branch(4, 0, a), Some(a_id));
        let b_id = memo.branch(4, 0, b).unwrap();
        let ab = memo.branch(4, a_id, b).unwrap();
        let ba = memo.branch(4, b_id, a).unwrap();
        assert_ne!(ab, ba);
        let k = key(ab, a.a, b.b, 50.0);
        memo.insert(4, k, Ok(42.0));
        assert_eq!(memo.get(4, k), Some(Ok(42.0)));
        assert_eq!(memo.get(4, key(ba, a.a, b.b, 50.0)), None);
        assert_eq!(memo.get(4, key(ab, a.a, b.b, 51.0)), None);
        assert_eq!(memo.get(5, k), None);
    }
}
