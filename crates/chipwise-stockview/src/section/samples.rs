//! Plane slices and above-plane loops depend only on material. Near-plane candidates still
//! require the current floor and hull proofs and live edge refinement.
//! Retain flat data only. Native meshes with lazy spatial indices have weak handles.
use super::{Grid2, PlaneFrame, Point2};
use chipwise_geom::TriMesh;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, Weak},
};

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Key {
    pub material: [u8; 32],
    pub frame: PlaneFrame,
    pub grid: Grid2,
    pub kind: Kind,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Above,
    // Slice vertices have already been cleaned at this tolerance.
    Slice(f64),
    Near(f64),
}

impl Key {
    fn len(&self) -> usize {
        let [width, height] = self.grid.dimensions();
        (width + 2) * (height + 2)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Name {
    Plane(Key),
    Boundary([u8; 32]),
}

struct Entry {
    key: Name,
    value: Arc<Payload>,
}

enum Payload {
    Slice(Box<[Box<[[f64; 3]]>]>),
    Above(Box<[Box<[Point2]>]>),
    Near(Box<[u64]>),
    Boundary(Weak<TriMesh>),
}

// Readers may continue using evicted data as query scratch. Only clone
// the Arc under the lock, so copying a large boundary cannot stall peers.
const PAYLOAD_BYTES: usize = size_of::<Payload>() + 2 * size_of::<usize>();

impl Payload {
    fn bytes(&self) -> usize {
        PAYLOAD_BYTES
            + match self {
                Self::Slice(loops) => {
                    size_of_val(&**loops) + loops.iter().map(|v| size_of_val(&**v)).sum::<usize>()
                }
                Self::Above(loops) => {
                    size_of_val(&**loops)
                        + loops
                            .iter()
                            .map(|points| size_of_val(&**points))
                            .sum::<usize>()
                }
                Self::Near(bits) => size_of_val(&**bits),
                // The weak handle can keep only the Arc allocation alive.
                // The mesh buffers and BVH drop with the last live view.
                Self::Boundary(_) => size_of::<TriMesh>() + 2 * size_of::<usize>(),
            }
    }
}

#[derive(Default)]
struct Entries {
    lru: VecDeque<Entry>,
    payload: usize,
    hits: u64,
    misses: u64,
    evictions: u64,
}

/// One native planner's material sample cache, shared by its trial views.
pub struct SectionStore {
    entries: Mutex<Entries>,
    index_bytes: usize,
    budget: usize,
}

/// Retention excludes scratch space owned by an executing query.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SectionStats {
    pub bytes: usize,
    pub entries: usize,
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
}

impl SectionStore {
    /// Reserve bounded index space up front. Never grow it during insertion.
    pub fn new(budget: usize) -> Option<Arc<Self>> {
        // Keep most of the budget for samples. Bound linear search even
        // when an engine is given a very large stock budget.
        let slots = (budget / 8 / size_of::<Entry>()).min(512);
        if slots == 0 {
            return None;
        }
        let lru = VecDeque::with_capacity(slots);
        // Include the owner, Arc counts and unused index slots.
        let index_bytes =
            lru.capacity() * size_of::<Entry>() + size_of::<Self>() + 2 * size_of::<usize>();
        if index_bytes >= budget {
            return None;
        }
        Some(Arc::new(Self {
            entries: Mutex::new(Entries {
                lru,
                ..Entries::default()
            }),
            index_bytes,
            budget,
        }))
    }

    pub fn stats(&self) -> SectionStats {
        let entries = self.entries.lock().unwrap_or_else(|p| p.into_inner());
        SectionStats {
            bytes: self.index_bytes + entries.payload,
            entries: entries.lru.len(),
            hits: entries.hits,
            misses: entries.misses,
            evictions: entries.evictions,
        }
    }

    pub(crate) fn fits(&self, len: usize) -> bool {
        PAYLOAD_BYTES + len.div_ceil(64) * size_of::<u64>() <= self.budget - self.index_bytes
    }

    // Clone the flat payload or upgrade a live mesh under the lock. A
    // dead handle is a miss and must leave room for its replacement.
    fn lookup<T>(
        &self,
        key: Name,
        acquire: impl FnOnce(&Arc<Payload>) -> Option<Arc<T>>,
    ) -> Option<Arc<T>> {
        let mut entries = self.entries.lock().unwrap_or_else(|p| p.into_inner());
        let Some(i) = entries.lru.iter().position(|e| e.key == key) else {
            entries.misses += 1;
            return None;
        };
        let entry = entries.lru.remove(i).unwrap();
        let Some(value) = acquire(&entry.value) else {
            entries.payload -= entry.value.bytes();
            entries.misses += 1;
            return None;
        };
        entries.hits += 1;
        entries.lru.push_back(entry);
        Some(value)
    }

    /// Cache only flat vertices. Rebuild the region, including any lazy
    /// indices, on the caller's own snapshot.
    pub(super) fn slice(
        &self,
        key: Key,
        build: impl FnOnce() -> Vec<Box<[[f64; 3]]>>,
    ) -> crate::Result<Vec<chipwise_geom::Contour2>> {
        let Kind::Slice(tolerance) = key.kind else {
            unreachable!("slice tolerance")
        };
        let name = Name::Plane(key);
        let read = |loops: &[Box<[[f64; 3]]>]| {
            loops
                .iter()
                .map(|points| {
                    chipwise_geom::Contour2::from_bulges(points, true, tolerance)
                        .map_err(super::geometry)
                })
                .collect::<crate::Result<Vec<_>>>()
        };
        if let Some(value) = self.lookup(name, |v| Some(v.clone())) {
            let Payload::Slice(loops) = value.as_ref() else {
                unreachable!("slice payload")
            };
            return read(loops);
        }
        let loops = build();
        let contours = read(&loops)?;
        self.publish(name, Payload::Slice(loops.into_boxed_slice()));
        Ok(contours)
    }

    pub(super) fn above(&self, key: &Key) -> Option<Vec<Vec<Point2>>> {
        let payload = self.lookup(Name::Plane(*key), |v| Some(v.clone()))?;
        let Payload::Above(loops) = payload.as_ref() else {
            return None;
        };
        Some(loops.iter().map(|points| points.to_vec()).collect())
    }

    pub(super) fn insert_above(&self, key: Key, loops: &[Vec<Point2>]) {
        debug_assert!(matches!(key.kind, Kind::Above));
        let charge = PAYLOAD_BYTES
            + loops.len() * size_of::<Box<[Point2]>>()
            + loops
                .iter()
                .map(|points| size_of_val(&points[..]))
                .sum::<usize>();
        if charge <= self.budget - self.index_bytes {
            let owned = loops
                .iter()
                .map(|points| points.as_slice().into())
                .collect();
            self.publish(Name::Plane(key), Payload::Above(owned));
        }
    }

    pub(super) fn get(&self, key: &Key) -> Option<Vec<bool>> {
        let payload = self.lookup(Name::Plane(*key), |v| Some(v.clone()))?;
        let Payload::Near(bits) = payload.as_ref() else {
            return None;
        };
        let len = key.len();
        let mut values = vec![false; len];
        for (chunk, word) in values.chunks_mut(64).zip(bits.iter()) {
            if *word != 0 {
                for (bit, value) in chunk.iter_mut().enumerate() {
                    *value = word & (1 << bit) != 0;
                }
            }
        }
        Some(values)
    }

    pub(super) fn insert(&self, key: Key, values: &[bool]) {
        debug_assert!(matches!(key.kind, Kind::Near(_)));
        if values.len() != key.len() || !self.fits(values.len()) {
            return;
        }
        let mut bits = vec![0u64; values.len().div_ceil(64)].into_boxed_slice();
        for (i, &value) in values.iter().enumerate() {
            bits[i / 64] |= u64::from(value) << (i % 64);
        }
        self.publish(Name::Plane(key), Payload::Near(bits));
    }

    pub(crate) fn boundary(&self, material: [u8; 32]) -> Option<Arc<TriMesh>> {
        self.lookup(Name::Boundary(material), |v| match v.as_ref() {
            Payload::Boundary(mesh) => mesh.upgrade(),
            _ => unreachable!("boundary key"),
        })
    }

    pub(crate) fn insert_boundary(&self, material: [u8; 32], mesh: &Arc<TriMesh>) {
        self.publish(
            Name::Boundary(material),
            Payload::Boundary(Arc::downgrade(mesh)),
        );
    }

    fn publish(&self, key: Name, value: Payload) {
        let charge = value.bytes();
        if charge > self.budget - self.index_bytes {
            return;
        }
        let mut entries = self.entries.lock().unwrap_or_else(|p| p.into_inner());
        if entries.lru.iter().any(|e| e.key == key) {
            return;
        }
        while entries.lru.len() == entries.lru.capacity()
            || entries.payload > self.budget - self.index_bytes - charge
        {
            let removed = entries.lru.pop_front().expect("one sample fits");
            entries.payload -= removed.value.bytes();
            entries.evictions += 1;
        }
        entries.payload += charge;
        entries.lru.push_back(Entry {
            key,
            value: Arc::new(value),
        });
    }
}

#[cfg(test)]
mod tests;
