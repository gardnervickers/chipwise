//! Stock for speculative arrival certificates.
use std::{borrow::Cow, cell::RefCell, collections::HashMap};

use crate::{
    clearance::ClearedColumns,
    section::{PathPoint, Point},
};

const MAX_MEMO_ENTRIES: usize = 65_536;

type Sweep = [PathPoint; 2];
type PrefixKey = (usize, [u64; 8]);
type ArrivalKey = (usize, [u64; 3]);

#[derive(Default)]
pub(super) struct WallArrivalMemo {
    prefixes: HashMap<PrefixKey, usize>,
    answers: HashMap<ArrivalKey, bool>,
}

impl Clone for WallArrivalMemo {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl WallArrivalMemo {
    pub(super) fn clear(&mut self) {
        self.prefixes.clear();
        self.answers.clear();
    }

    fn extend(&mut self, prefix: usize, [from, to]: Sweep) -> Option<usize> {
        let key = (
            prefix,
            [
                from.x.to_bits(),
                from.y.to_bits(),
                from.z_chart_depth.to_bits(),
                from.kind as u64,
                to.x.to_bits(),
                to.y.to_bits(),
                to.z_chart_depth.to_bits(),
                to.kind as u64,
            ],
        );
        let count = self.prefixes.len();
        if count >= MAX_MEMO_ENTRIES {
            return self.prefixes.get(&key).copied();
        }
        Some(*self.prefixes.entry(key).or_insert(count + 1))
    }
}

/// Keep the same chronological prefix as an eager trial clone. Only a
/// certificate that reads stock needs its pending stamps materialised.
pub(super) struct TrialStock<'a> {
    stock: Cow<'a, ClearedColumns>,
    pending: Vec<Sweep>,
    memo: Option<&'a RefCell<WallArrivalMemo>>,
    prefix: Option<usize>,
}

impl<'a> TrialStock<'a> {
    pub(super) fn new(stock: &'a ClearedColumns) -> Self {
        Self {
            stock: Cow::Borrowed(stock),
            pending: Vec::new(),
            memo: None,
            prefix: None,
        }
    }

    pub(super) fn wall(stock: &'a ClearedColumns, memo: &'a RefCell<WallArrivalMemo>) -> Self {
        Self {
            memo: Some(memo),
            prefix: Some(0),
            ..Self::new(stock)
        }
    }

    pub(super) fn stamp(&mut self, a: PathPoint, b: PathPoint) {
        if let (Some(memo), Some(prefix)) = (self.memo, self.prefix) {
            self.prefix = memo.borrow_mut().extend(prefix, [a, b]);
        }
        self.pending.push([a, b]);
    }

    pub(super) fn get(&mut self) -> &ClearedColumns {
        let stock = self.stock.to_mut();
        for [a, b] in self.pending.drain(..) {
            stock.stamp(a, b);
        }
        stock
    }

    pub(super) fn clear_wall_arrival(&mut self, [x, y]: Point, depth: f64) -> bool {
        let key = self
            .prefix
            .map(|prefix| (prefix, [x, y, depth].map(f64::to_bits)));
        let lookup = self.memo.zip(key);
        if let Some((memo, key)) = lookup
            && let Some(answer) = memo.borrow().answers.get(&key)
        {
            return *answer;
        }
        let answer = self.get().clear_arrival([x, y], depth);
        if let Some((memo, key)) = lookup {
            let mut memo = memo.borrow_mut();
            if memo.answers.len() < MAX_MEMO_ENTRIES {
                memo.answers.insert(key, answer);
            }
        }
        answer
    }
}

