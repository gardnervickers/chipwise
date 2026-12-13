//! Verifying traces for incremental CAM stages. Each stage owns a bounded
//! table with its own key, read record and result types. A lookup requires
//! both equality of the keyed inputs and verification of the recorded reads.

use std::collections::VecDeque;

/// Key deterministic stage inputs whose Serde representation covers every
/// field the stage reads. Map order and signed zeros remain distinct. NaNs disable reuse.
pub fn input_key<T: serde::Serialize + ?Sized>(value: &T) -> Option<[u8; 32]> {
    chipwise_camcore::pipeline::FingerprintHasher::exact_value(value).map(|key| *key.as_bytes())
}

/// The typed inputs and read evidence that produced one stage result.
#[derive(Clone, Debug)]
pub struct Trace<K, R, V> {
    pub(crate) key: K,
    pub(crate) reads: R,
    pub(crate) value: V,
    pub(crate) bytes: usize,
}

/// Process-level bypass for end-to-end comparisons. Each stage samples
/// this setting when its store is constructed.
pub fn reuse_enabled() -> bool {
    std::env::var_os("CHIPWISE_DISABLE_TRACE_REUSE").as_deref() != Some(std::ffi::OsStr::new("1"))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TraceStats {
    pub hits: u64,
    pub key_misses: u64,
    pub verification_misses: u64,
    pub evictions: u64,
}

/// A stage's least-recently-used traces, local to its owning session.
#[derive(Clone, Debug)]
pub struct TraceStore<K, R, V> {
    pub(crate) entries: VecDeque<Trace<K, R, V>>,
    pub(crate) bytes: usize,
    max_entries: usize,
    max_bytes: usize,
    stats: TraceStats,
}

impl<K: PartialEq, R, V> TraceStore<K, R, V> {
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            bytes: 0,
            max_entries: if reuse_enabled() { max_entries } else { 0 },
            max_bytes,
            stats: TraceStats::default(),
        }
    }

    /// A permanently cold store, also usable alongside enabled stores in
    /// one process.
    pub fn disabled() -> Self {
        Self::new(0, 0)
    }

    pub fn is_enabled(&self) -> bool {
        self.max_entries != 0
    }

    /// Would one additional entry fit without displacing any existing entry?
    /// A snapshot of both limits, valid until the next mutation. No reservation.
    pub fn can_fit_without_eviction(&self, bytes: usize) -> bool {
        self.entries.len() < self.max_entries && bytes <= self.max_bytes - self.bytes
    }

    pub fn stats(&self) -> TraceStats {
        self.stats
    }

    /// A successful verification refreshes the entry. Verification failure
    /// discards it so an invalid result cannot be returned by a later call.
    pub fn get(&mut self, key: &K, verify: impl FnOnce(&R, &V) -> bool) -> Option<&V> {
        self.verified(key, |r, v| Some(verify(r, v)))
            .map(|trace| &trace.value)
    }

    /// Recover verified evidence from a previous execution, for example
    /// the unchanged prefix of a stage whose complete key now differs.
    pub fn best_verified<S: Ord, T>(
        &mut self,
        verify: impl Fn(&K, &R, &V) -> Option<(S, T)>,
    ) -> Option<T> {
        if !self.is_enabled() {
            return None;
        }
        let match_at = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                verify(&entry.key, &entry.reads, &entry.value)
                    .map(|(score, found)| (score, index, found))
            })
            .max_by(|a, b| a.0.cmp(&b.0));
        let Some((_, index, found)) = match_at else {
            self.stats.verification_misses += 1;
            return None;
        };
        self.stats.hits += 1;
        let entry = self.entries.remove(index).expect("verified trace");
        self.entries.push_back(entry);
        Some(found)
    }

    /// An interrupted check returns None. It proves neither a hit nor a
    /// mismatch. Restore the original evidence at its original LRU position
    /// so the next caller must verify it from the start.
    pub(crate) fn verified(
        &mut self,
        key: &K,
        verify: impl FnOnce(&R, &V) -> Option<bool>,
    ) -> Option<&Trace<K, R, V>> {
        if !self.is_enabled() {
            return None;
        }
        let Some(index) = self.entries.iter().position(|entry| &entry.key == key) else {
            self.stats.key_misses += 1;
            return None;
        };
        let entry = self.entries.remove(index)?;
        self.bytes -= entry.bytes;
        let Some(valid) = verify(&entry.reads, &entry.value) else {
            self.bytes += entry.bytes;
            self.entries.insert(index, entry);
            return None;
        };
        if !valid {
            self.stats.verification_misses += 1;
            return None;
        }
        self.stats.hits += 1;
        self.bytes += entry.bytes;
        self.entries.push_back(entry);
        self.entries.back()
    }

    /// Plans keyed without stamped settings can have several valid answers
    /// under the same key. A different answer today does not invalidate an
    /// older one when an edit is undone. Try the most recent answer first.
    /// Discard corrupt answers immediately, including their byte charge.
    pub(crate) fn matching(
        &mut self,
        key: &K,
        intact: impl Fn(&V) -> bool,
        applies: impl Fn(&R, &V) -> bool,
    ) -> Option<&V> {
        if !self.is_enabled() {
            return None;
        }
        let mut found = false;
        for index in (0..self.entries.len()).rev() {
            let entry = &self.entries[index];
            if &entry.key != key {
                continue;
            }
            found = true;
            if !intact(&entry.value) {
                self.bytes -= self.entries.remove(index)?.bytes;
                continue;
            }
            if applies(&entry.reads, &entry.value) {
                self.stats.hits += 1;
                let entry = self.entries.remove(index)?;
                self.entries.push_back(entry);
                return self.entries.back().map(|entry| &entry.value);
            }
        }
        if found {
            self.stats.verification_misses += 1;
        } else {
            self.stats.key_misses += 1;
        }
        None
    }

    /// Keep the earlier answers as well, so undoing a run of edits finds
    /// each of them. They are subject to the same byte and entry limits as
    /// every other trace, least recently used first. Used by the operation
    /// path store.
    pub(crate) fn insert_variant(&mut self, key: K, reads: R, value: V, bytes: usize) {
        self.append(key, reads, value, bytes);
    }

    /// Replace any prior trace for these inputs. The caller supplies the
    /// retained size, including any heap allocations it wants charged.
    pub fn insert(&mut self, key: K, reads: R, value: V, bytes: usize) {
        if let Some(index) = self.entries.iter().position(|entry| entry.key == key) {
            self.bytes -= self.entries.remove(index).expect("located trace").bytes;
        }
        self.append(key, reads, value, bytes);
    }

    fn append(&mut self, key: K, reads: R, value: V, bytes: usize) {
        if self.max_entries == 0 || bytes > self.max_bytes {
            return;
        }
        while self.entries.len() >= self.max_entries || self.bytes > self.max_bytes - bytes {
            self.pop_oldest();
        }
        self.bytes += bytes;
        self.entries.push_back(Trace {
            key,
            reads,
            value,
            bytes,
        });
    }

    pub(crate) fn pop_oldest(&mut self) -> Option<V> {
        let entry = self.entries.pop_front()?;
        self.stats.evictions += 1;
        self.bytes -= entry.bytes;
        Some(entry.value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_verification_preserves_charge_order_and_requires_a_new_check() {
        let mut store = TraceStore::new(3, 6);
        if !store.is_enabled() {
            return;
        }
        for i in 0..3 {
            store.insert(i, i, i * 2, 2);
        }
        let stats = store.stats();
        assert!(store.verified(&1, |_, _| None).is_none());
        assert_eq!(store.stats(), stats);
        assert_eq!(store.bytes, 6);
        assert!(store.entries.iter().map(|entry| entry.key).eq([0, 1, 2]));
        assert!(store.get(&1, |_, _| false).is_none());
        assert_eq!(store.stats().verification_misses, 1);
        assert_eq!(store.bytes, 4);
        assert!(store.get(&1, |_, _| true).is_none());
        assert_eq!(store.get(&2, |reads, value| *reads * 2 == *value), Some(&4));
    }

    #[test]
    fn exact_input_keys_preserve_map_order() {
        struct Ordered([u8; 2]);
        impl serde::Serialize for Ordered {
            fn serialize<S: serde::Serializer>(&self, encoder: S) -> Result<S::Ok, S::Error> {
                encoder.collect_map(self.0.iter().map(|k| (k, 1)))
            }
        }
        assert_ne!(
            input_key(&Ordered([1, 2])).unwrap(),
            input_key(&Ordered([2, 1])).unwrap()
        );
    }

    #[test]
    fn reuse_rechecks_the_reads_and_matches_a_fresh_result_through_edits() {
        let mut store = TraceStore::new(2, 4);
        // The stage selects one coupon column and doubles its current height.
        let mut evaluated = 0;
        for (stock, column, calls) in [
            ([2, 3], 0, 1),
            ([2, 9], 0, 1),
            ([4, 9], 0, 2),
            ([4, 9], 1, 3),
            ([4, 9], 0, 3),
        ] {
            let fresh = || stock[column] * 2;
            let actual = store
                .get(&column, |height, _| *height == stock[column])
                .copied()
                .unwrap_or_else(|| {
                    evaluated += 1;
                    let value = fresh();
                    store.insert(column, stock[column], value, 2);
                    value
                });
            assert_eq!(actual, fresh());
            assert_eq!(evaluated, calls);
        }
        // An oversized replacement also discards its previous result.
        store.insert(0, 7, 14, 5);
        assert!(store.get(&0, |_, _| true).is_none());
    }

    /// A key keeps every answer the byte budget holds, each found again by
    /// the reads it was made with. Past the budget the answer used longest
    /// ago goes first, under whichever key the new one is.
    #[test]
    fn a_key_keeps_its_answers_within_the_byte_budget() {
        let mut store = TraceStore::new(usize::MAX, 4);
        let found = |store: &mut TraceStore<u8, usize, usize>, key: u8, reads: usize| {
            store
                .matching(&key, |_| true, |kept, _| *kept == reads)
                .copied()
        };
        for answer in 0..4 {
            store.insert_variant(0, answer, 10 * answer, 1);
        }
        for answer in 0..4 {
            assert_eq!(found(&mut store, 0, answer), Some(10 * answer));
        }
        // Use the first again: the second is now the one used longest ago.
        assert_eq!(found(&mut store, 0, 0), Some(0));
        store.insert_variant(0, 4, 40, 1);
        assert_eq!(found(&mut store, 0, 1), None);
        for answer in [0, 2, 3, 4] {
            assert_eq!(found(&mut store, 0, answer), Some(10 * answer));
        }
        // Two bytes under another key take the place of the two used
        // longest ago.
        store.insert_variant(1, 0, 7, 2);
        assert_eq!(found(&mut store, 0, 0), None);
        assert_eq!(found(&mut store, 0, 2), None);
        assert_eq!(found(&mut store, 0, 3), Some(30));
        assert_eq!(found(&mut store, 0, 4), Some(40));
        assert_eq!(found(&mut store, 1, 0), Some(7));
        assert_eq!(store.bytes, 4);
    }
}
