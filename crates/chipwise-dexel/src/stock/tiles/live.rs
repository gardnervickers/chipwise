//! Reuse an assembled contact-free grid under a new clock. A hit must
//! produce the same sweep indices and tile names as a fresh traversal.
use super::{HASH_CHUNK, ReplayNames, Run};
use crate::stock::{Ray, RecordedMove, RecordedSweep, ReplayVec, SweptStock, check_canceled};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex, Weak, atomic::AtomicBool};

type Key = [u8; 32];
type GridHit = ([ReplayVec<Ray>; 3], Arc<ReplayNames>, f64);

/// One weak reference to the latest eligible replay's ray directories.
/// Does not retain ray buffers, clocks, sweeps or a judgment. A dead entry
/// holds only its inline metadata and the four Arc allocation headers,
/// including the dropped values' inline storage. The next entry replaces it.
#[derive(Default)]
pub struct LiveSweep(Mutex<Option<Entry>>);

#[derive(Clone)]
struct Entry {
    key: Key,
    rays: [Weak<Vec<Ray>>; 3],
    names: Weak<ReplayNames>,
    remaining: f64,
}

// Three Arc<Vec<Ray>> controls and one Arc<ReplayNames> control are the
// only pinned allocations. The host reserves 512 bytes from its tile budget.
const _: () = assert!(
    size_of::<LiveSweep>()
        + 3 * size_of::<Vec<Ray>>()
        + size_of::<ReplayNames>()
        + 8 * size_of::<usize>()
        <= 512
);

impl LiveSweep {
    pub(in crate::stock) fn get(&self, key: Key) -> Option<GridHit> {
        let entry = self
            .0
            .lock()
            .expect("live sweep")
            .as_ref()
            .filter(|entry| entry.key == key)
            .cloned()?;
        // If an owner raced away, dropping partially upgraded grids may
        // release their ray storage. Do that outside the slot's lock.
        let names = entry.names.upgrade()?;
        let [x, y, z] = &entry.rays;
        Some((
            [x.upgrade()?, y.upgrade()?, z.upgrade()?].map(ReplayVec::Live),
            names,
            entry.remaining,
        ))
    }

    pub(in crate::stock) fn remember(&self, key: Key, stock: &SweptStock) {
        let Some(names) = stock.replay_geometry.as_ref() else {
            return;
        };
        let [ReplayVec::Live(x), ReplayVec::Live(y), ReplayVec::Live(z)] = &stock.rays else {
            return;
        };
        *self.0.lock().expect("live sweep") = Some(Entry {
            key,
            rays: [x, y, z].map(Arc::downgrade),
            names: Arc::downgrade(names),
            remaining: stock.remaining_mm3,
        });
    }
}

impl<'a> Run<'a> {
    pub(in crate::stock) fn live_key(
        &self,
        sweeps: &[RecordedSweep],
        moves: &[RecordedMove],
        canceled: &AtomicBool,
    ) -> Result<Option<(&'a LiveSweep, Key)>, String> {
        let Some((store, prefix)) = self.store.and_then(|s| s.live_sweep()).zip(self.prefix) else {
            return Ok(None);
        };
        // Prefix binds stock, remount and grid. Each group digest already
        // covers its length and ordered ray geometry, collision and rotary
        // flags. Add motion attribution, component and exact parameter
        // ranges to bind every other compiled field except the clock.
        let mut hash = Sha256::new();
        hash.update(b"chipwise assembled replay rays 1");
        hash.update(prefix);
        hash.update(self.groups.len().to_le_bytes());
        for chunk in self.groups.chunks(HASH_CHUNK) {
            check_canceled(canceled)?;
            for group in chunk {
                hash.update(group.digest);
            }
        }
        hash.update(moves.len().to_le_bytes());
        for (i, m) in moves.iter().enumerate() {
            if i % 4096 == 0 {
                check_canceled(canceled)?;
            }
            hash.update(m.line.to_le_bytes());
            hash.update([m.op.is_some() as u8, m.source.is_some() as u8]);
            if let Some(op) = m.op {
                hash.update(op.to_le_bytes());
            }
            if let Some(source) = m.source {
                hash.update(source.span.to_le_bytes());
                hash.update(source.index.to_le_bytes());
            }
        }
        for chunk in sweeps.chunks(HASH_CHUNK) {
            check_canceled(canceled)?;
            for s in chunk {
                hash.update(s.motion.to_le_bytes());
                hash.update([s.component as u8]);
                hash.update(s.f0.to_le_bytes());
                hash.update(s.f1.to_le_bytes());
            }
        }
        Ok(Some((store, hash.finalize().into())))
    }
}
