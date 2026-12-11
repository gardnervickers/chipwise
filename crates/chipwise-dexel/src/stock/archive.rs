//! Lossless dexel histories. A contiguous run needs just its first lower
//! endpoint, then an upper endpoint and source per interval.
use super::{Interval, Range, UNCUT};
use std::hash::{Hash, Hasher};

pub(super) fn endpoint(bits: [u32; 3]) -> f64 {
    f64::from_bits(u64::from(bits[0]) | (u64::from(bits[1]) << 32))
}

#[derive(Debug)]
pub(super) enum Archive {
    Plain(Vec<Interval>),
    Contiguous { low: f64, entries: Box<[[u32; 3]]> },
}

impl PartialEq for Archive {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Plain(a), Self::Plain(b)) => a.iter().map(key).eq(b.iter().map(key)),
            (Self::Contiguous { low: a, entries: x }, Self::Contiguous { low: b, entries: y }) => {
                a.to_bits() == b.to_bits() && x == y
            }
            _ => false,
        }
    }
}

impl Eq for Archive {}

fn key(interval: &Interval) -> (u64, u64, u32) {
    (
        interval.range.low.to_bits(),
        interval.range.high.to_bits(),
        interval.source,
    )
}

/// Contiguous entries sampled by the interning hash.
const HASHED_ENTRIES: usize = 32;

impl Hash for Archive {
    fn hash<H: Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self).hash(state);
        match self {
            Self::Plain(entries) => entries.iter().map(key).for_each(|entry| entry.hash(state)),
            Self::Contiguous { low, entries } => {
                low.to_bits().hash(state);
                // Interning hashes every changed ray, and long histories
                // dominate replay time. Equal archives still hash equally;
                // a sampled collision only costs an equality check.
                entries.len().hash(state);
                let stride = entries.len().div_ceil(HASHED_ENTRIES).max(1);
                for entry in entries.iter().rev().step_by(stride) {
                    entry.hash(state);
                }
            }
        }
    }
}

/// Packs an interval's upper endpoint and source as a contiguous entry.
pub(super) fn entry(high: f64, source: u32) -> [u32; 3] {
    let bits = high.to_bits();
    [bits as u32, (bits >> 32) as u32, source]
}

pub(super) struct Filtered<'a, K> {
    archive: &'a Archive,
    keep: K,
    next: usize,
}

impl<K: Fn(u32) -> bool> Iterator for Filtered<'_, K> {
    type Item = Interval;

    fn next(&mut self) -> Option<Interval> {
        let start = self.next.min(self.archive.len());
        let found = match self.archive {
            Archive::Plain(entries) => entries[start..]
                .iter()
                .position(|entry| (self.keep)(entry.source)),
            Archive::Contiguous { entries, .. } => entries[start..]
                .iter()
                .position(|entry| (self.keep)(entry[2])),
        };
        let index = start + found?;
        self.next = index + 1;
        self.archive.get(index)
    }
}

impl Default for Archive {
    fn default() -> Self {
        Self::Plain(Vec::new())
    }
}

impl Archive {
    pub(super) fn new(mut intervals: Vec<Interval>, compact: bool) -> Self {
        if compact {
            if intervals.len() >= 4
                && intervals
                    .windows(2)
                    .all(|pair| pair[0].range.high.to_bits() == pair[1].range.low.to_bits())
            {
                let low = intervals[0].range.low;
                let entries = intervals
                    .into_iter()
                    .map(|interval| entry(interval.range.high, interval.source))
                    .collect();
                return Self::Contiguous { low, entries };
            }
            intervals.shrink_to_fit();
        }
        Self::Plain(intervals)
    }

    /// The same history with each removed run's source mapped. The form and
    /// the retained capacity are kept.
    pub(super) fn map_sources(&self, map: impl Fn(u32) -> u32) -> Self {
        let mapped = |source| if source == UNCUT { source } else { map(source) };
        match self {
            Self::Plain(entries) => {
                let mut copy = Vec::with_capacity(entries.capacity());
                copy.extend(entries.iter().map(|interval| Interval {
                    range: interval.range,
                    source: mapped(interval.source),
                }));
                Self::Plain(copy)
            }
            Self::Contiguous { low, entries } => Self::Contiguous {
                low: *low,
                entries: entries
                    .iter()
                    .map(|&[a, b, source]| [a, b, mapped(source)])
                    .collect(),
            },
        }
    }

    pub(super) fn bytes(&self) -> usize {
        let storage = match self {
            Self::Plain(entries) => entries.capacity() * size_of::<Interval>(),
            Self::Contiguous { entries, .. } => size_of_val(entries.as_ref()),
        };
        size_of::<Self>() + 2 * size_of::<usize>() + storage
    }

    pub(super) fn len(&self) -> usize {
        match self {
            Self::Plain(entries) => entries.len(),
            Self::Contiguous { entries, .. } => entries.len(),
        }
    }

    pub(super) fn get(&self, index: usize) -> Option<Interval> {
        match self {
            Self::Plain(entries) => entries.get(index).copied(),
            Self::Contiguous { low, entries } => {
                let entry = *entries.get(index)?;
                let low = if index == 0 {
                    *low
                } else {
                    endpoint(entries[index - 1])
                };
                Some(Interval {
                    range: Range::new(low, endpoint(entry)),
                    source: entry[2],
                })
            }
        }
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = Interval> + '_ {
        self.from(0)
    }

    /// Intervals whose source passes `keep`, in order, decoding only those.
    pub(super) fn filtered<K: Fn(u32) -> bool>(&self, keep: K) -> Filtered<'_, K> {
        Filtered {
            archive: self,
            keep,
            next: 0,
        }
    }

    pub(super) fn from(&self, first: usize) -> impl Iterator<Item = Interval> + '_ {
        (first..self.len()).map(|index| self.get(index).expect("indexed interval"))
    }

    pub(super) fn has_material(&self, range: Range) -> bool {
        match self {
            Self::Plain(entries) => {
                let first = entries.partition_point(|entry| entry.range.high <= range.low);
                entries[first..]
                    .iter()
                    .take_while(|entry| entry.range.low < range.high)
                    .any(|entry| entry.source == UNCUT)
            }
            Self::Contiguous { low, entries } => {
                let first = entries.partition_point(|&entry| endpoint(entry) <= range.low);
                let mut low = first.checked_sub(1).map_or(*low, |i| endpoint(entries[i]));
                for &entry in &entries[first..] {
                    if low.partial_cmp(&range.high) != Some(std::cmp::Ordering::Less) {
                        break;
                    }
                    if entry[2] == UNCUT {
                        return true;
                    }
                    low = endpoint(entry);
                }
                false
            }
        }
    }

    pub(super) fn partition_upper(&self, before: impl Fn(f64) -> bool) -> usize {
        match self {
            Self::Plain(entries) => entries.partition_point(|entry| before(entry.range.high)),
            Self::Contiguous { entries, .. } => {
                entries.partition_point(|&entry| before(endpoint(entry)))
            }
        }
    }

    pub(super) fn partition_point(&self, mut before: impl FnMut(&Interval) -> bool) -> usize {
        if let Self::Plain(entries) = self {
            return entries.partition_point(before);
        }
        let mut low = 0;
        let mut high = self.len();
        while low < high {
            let middle = low.midpoint(high);
            if before(&self.get(middle).expect("indexed interval")) {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }
}
