//! Exact unsigned target distances, independent of the stock decision.
//! Only query these after deciding that the current cell needs a distance.

use super::{Block, Grid, Judged, PartMesh, Point, REPLAY_TILE, VerdictBlock, VerdictStore};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};

// Bound staged entries awaiting a completed judgement. In addition, each
// active worker builds at most one tile of indices and f64 values at once.
const PENDING_BYTES: usize = 8 << 20;
const _: () = assert!(REPLAY_TILE.pow(3) <= u16::MAX as usize + 1);

pub(super) struct Target {
    prefix: Sha256,
    pending: Mutex<Pending>,
}

#[derive(Default)]
struct Pending {
    bytes: usize,
    entries: Vec<Judged>,
}

impl Target {
    pub(super) fn new(grid: Grid, surface: [u8; 32]) -> Self {
        // Grid::point uses min and pitch in the same frame as the mesh.
        // Include the layout because the sample indices are tile local.
        let mut prefix = Sha256::new();
        prefix.update(b"chipwise target distances 1");
        prefix.update(surface);
        for x in grid.min.into_iter().chain(grid.pitch) {
            prefix.update(x.to_bits().to_le_bytes());
        }
        for n in grid.dims.into_iter().chain([REPLAY_TILE]) {
            prefix.update((n as u64).to_le_bytes());
        }
        Self {
            prefix,
            pending: Mutex::default(),
        }
    }

    fn key(&self, begin: [usize; 3]) -> [u8; 32] {
        let mut hash = self.prefix.clone();
        for n in begin {
            hash.update((n as u64).to_le_bytes());
        }
        hash.finalize().into()
    }

    pub(super) fn finish(self) -> Vec<Judged> {
        self.pending.into_inner().unwrap().entries
    }
}

// Parallel arrays avoid padding every 16-bit index to eight bytes.
// An absent index says nothing, including whether the distance is zero.
pub(super) struct Distances {
    indices: Box<[u16]>,
    values: Box<[f64]>,
}

impl Distances {
    pub(super) fn bytes(&self) -> usize {
        size_of_val(self.indices.as_ref()) + size_of_val(self.values.as_ref())
    }
}

#[derive(Default)]
pub(super) struct Reader {
    cached: Option<Arc<VerdictBlock>>,
    cursor: usize,
    indices: Vec<u16>,
    values: Vec<f64>,
}

impl Reader {
    pub(super) fn distance(
        &mut self,
        target: &Target,
        store: &dyn VerdictStore,
        begin: [usize; 3],
        indices: [usize; 3],
        part: &PartMesh,
        point: Point,
    ) -> f64 {
        let [x, y, z] = std::array::from_fn(|i| indices[i] - begin[i]);
        let id = (x + REPLAY_TILE * (y + REPLAY_TILE * z)) as u16;
        if self.cached.is_none() && self.indices.is_empty() {
            self.cached = store.lookup(&target.key(begin));
        }
        if let Some(block) = &self.cached {
            let Block::Distances(saved) = &block.0 else {
                unreachable!("target distance key")
            };
            // RunGrid::block visits centres in increasing X-major order.
            while let Some(&old) = saved.indices.get(self.cursor) {
                if old >= id {
                    if old == id {
                        return saved.values[self.cursor];
                    }
                    break;
                }
                self.cursor += 1;
            }
            // A different cut can request additional cells. Keep the
            // immutable entry intact and compute those samples directly.
            return part.distance(point);
        }
        let value = part.distance(point);
        self.indices.push(id);
        self.values.push(value);
        value
    }

    pub(super) fn stage(self, target: &Target, begin: [usize; 3]) {
        if self.indices.is_empty() {
            return;
        }
        let block = Arc::new(VerdictBlock(Block::Distances(Distances {
            indices: self.indices.into_boxed_slice(),
            values: self.values.into_boxed_slice(),
        })));
        let bytes = block.estimated_bytes() + size_of::<Judged>();
        let mut pending = target.pending.lock().unwrap();
        if pending.bytes + bytes <= PENDING_BYTES {
            pending.bytes += bytes;
            pending.entries.push((target.key(begin), block));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Store(Option<Judged>);
    impl VerdictStore for Store {
        fn lookup(&self, key: &[u8; 32]) -> Option<Arc<VerdictBlock>> {
            self.0
                .as_ref()
                .filter(|(saved, _)| saved == key)
                .map(|(_, block)| block.clone())
        }
        fn insert(&self, _: [u8; 32], _: Arc<VerdictBlock>) {
            unreachable!()
        }
    }

    #[test]
    fn concurrent_staging_fills_only_the_available_space() {
        let grid = Grid::new([0.; 3], [64., 16., 16.], 1.).unwrap();
        let part = PartMesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let target = Target::new(grid, part.surface_fingerprint());
        // Leave room for exactly one entry with a single centre.
        let charge =
            size_of::<Judged>() + size_of::<VerdictBlock>() + size_of::<u16>() + size_of::<f64>();
        target.pending.lock().unwrap().bytes = PENDING_BYTES - charge;
        let begins = [0, 1, 2, 3].map(|i| [i * REPLAY_TILE, 0, 0]);
        let ready = std::sync::Barrier::new(begins.len());
        let read = |begin, store: &Store| {
            let mut reader = Reader::default();
            let point = grid.point(begin);
            let actual = reader.distance(&target, store, begin, begin, &part, point);
            assert_eq!(actual.to_bits(), part.distance(point).to_bits());
            reader
        };
        std::thread::scope(|scope| {
            let (target, ready, read) = (&target, &ready, &read);
            for begin in &begins {
                scope.spawn(move || {
                    ready.wait();
                    read(*begin, &Store(None)).stage(target, *begin);
                });
            }
        });
        let mut pending = target.pending.lock().unwrap();
        assert_eq!(pending.bytes, PENDING_BYTES);
        assert_eq!(pending.entries.len(), 1);
        let store = Store(pending.entries.pop());
        drop(pending);
        let mut hits = 0;
        for begin in begins {
            let reader = read(begin, &store);
            hits += usize::from(reader.cached.is_some());
            reader.stage(&target, begin);
        }
        assert_eq!(hits, 1);
        assert_eq!(target.pending.lock().unwrap().bytes, PENDING_BYTES);
        assert!(target.finish().is_empty());
    }

    #[test]
    fn missing_cells_are_computed_between_exact_sparse_samples() {
        let grid = Grid::new([0.; 3], [16.; 3], 1.).unwrap();
        let part = PartMesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let target = Target::new(grid, part.surface_fingerprint());
        let begin = [0; 3];
        let end = [REPLAY_TILE - 1; 3];
        let sample = |reader: &mut Reader, store: &Store, at| {
            let point = grid.point(at);
            let distance = reader.distance(&target, store, begin, at, &part, point);
            assert_eq!(distance.to_bits(), part.distance(point).to_bits());
            distance
        };
        let mut initial = Reader::default();
        sample(&mut initial, &Store(None), begin);
        let last = sample(&mut initial, &Store(None), end);
        assert_ne!(last, f64::from(last as f32));
        initial.stage(&target, begin);
        let store = Store(target.pending.lock().unwrap().entries.pop());
        assert_eq!(
            store.0.as_ref().unwrap().1.estimated_bytes(),
            size_of::<VerdictBlock>() + 2 * (size_of::<u16>() + size_of::<f64>())
        );
        let mut reader = Reader::default();
        for at in [begin, [1, 0, 0], [0, 1, 0], [0, 0, 1], end] {
            sample(&mut reader, &store, at);
        }
        assert!(reader.cached.is_some());
        reader.stage(&target, begin);
        assert!(target.finish().is_empty());
    }
}
