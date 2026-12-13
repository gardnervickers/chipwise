//! The questions clearance queries ask of remaining stock, with their answers.
//!
//! A logged [StockDistance] records every question its [DistanceSource]
//! methods are asked and the exact answer. Another snapshot that gives the
//! same answer to each question is indistinguishable to whatever asked them.
//! Answers are compared bit for bit; large ones are kept as a 128-bit hash
//! of their bits.
//!
//! The hash only has to tell two answers apart within one process: a log
//! is never stored or sent. A clearance query can visit a whole stock mesh,
//! so it is a fast keyed hash, not a cryptographic one.
//!
//! A log of a dexel snapshot can also keep where each answer was read
//! ([SourceLog::with_tiles]). A snapshot with the same material there, and
//! the same whole-stock facts read, gives every answer again without being
//! asked. Boundary answers have such a footprint only on the native contour,
//! whose triangles near a box, and their order, depend on nearby rays alone.
//! A question read from the global boundary (its box, when the boundary
//! leaves the stock's box) or from a failed one has none, and the log is
//! then verified by asking every question again.

use std::{
    hash::{BuildHasher, Hasher},
    mem::{size_of, size_of_val},
    sync::{Arc, Mutex},
};

use chipwise_contact::{BoundaryTriangle, ContactError, DistanceSource};
use chipwise_geom::{Aabb3, Point3, Unit3};

use super::StockDistance;
use crate::StockReadTiles;

/// Two independent 64-bit hashes of the same bytes.
type Digest = [u64; 2];

struct Hash128([ahash::AHasher; 2]);

impl Default for Hash128 {
    fn default() -> Self {
        // Fixed keys: equal bytes hash equally for the life of the process.
        let keyed = |key: u64| {
            ahash::RandomState::with_seeds(key, !key, key.rotate_left(17), key.rotate_left(41))
                .build_hasher()
        };
        Self([keyed(0x9e37_79b9_7f4a_7c15), keyed(0xc2b2_ae3d_27d4_eb4f)])
    }
}

impl Hash128 {
    fn update(&mut self, bytes: &[u8]) {
        for lane in &mut self.0 {
            lane.write(bytes);
        }
    }

    fn words<const N: usize>(&mut self, words: [u64; N]) {
        for word in words {
            self.update(&word.to_le_bytes());
        }
    }

    fn finish(self) -> Digest {
        self.0.map(|lane| lane.finish())
    }
}

/// One question asked of remaining stock and its answer, in bits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceRead {
    RoundEnclosure(Option<([u64; 3], [u64; 3], u64)>),
    Bounds(Option<[u64; 6]>),
    NearestBoundary {
        point: [u64; 3],
        nearest: Option<[u64; 3]>,
    },
    NearestBoundaryBatch {
        points: Digest,
        nearest: Digest,
    },
    BoundaryCandidates {
        bounds: [u64; 6],
        triangles: Digest,
    },
    Contains {
        point: [u64; 3],
        inside: bool,
    },
    ContainsBatch {
        points: Digest,
        inside: Digest,
    },
    OutsideRadius {
        point: [u64; 3],
        distance: u64,
        radius: u64,
    },
    CylinderSupport {
        origin: [u64; 3],
        direction: [u64; 3],
        support: Option<u64>,
    },
}

/// The questions a logged [StockDistance] and its clones were asked, with
/// the arguments needed to ask them again.
#[derive(Clone)]
pub struct SourceLog(Arc<Mutex<Recording>>);

type Entry = (SourceRead, Question);
const ARC_HEADER: usize = 2 * size_of::<usize>();

struct Recording {
    entries: Vec<Entry>,
    batch_bytes: usize,
    limit: Option<usize>,
    /// Where every answer so far was read, while each had a footprint.
    tiles: Option<StockReadTiles>,
}

/// An immutable prefix of the questions recorded by a distance source.
#[derive(Clone)]
pub struct FrozenSourceLog {
    entries: Arc<[Entry]>,
    batch_bytes: usize,
    tiles: Option<Arc<StockReadTiles>>,
}

impl FrozenSourceLog {
    const BASE_BYTES: usize = size_of::<Self>() + ARC_HEADER;

    /// Includes the handle, entry allocation, the retained batch arguments
    /// and the footprint.
    pub fn retained_bytes(&self) -> usize {
        Self::BASE_BYTES
            + size_of_val(self.entries.as_ref())
            + self.batch_bytes
            + self
                .tiles
                .as_ref()
                .map_or(0, |tiles| ARC_HEADER + tiles.retained_bytes())
    }

    /// Where every recorded answer was read, when each has a footprint.
    /// A snapshot it [holds](StockReadTiles::holds) for gives every answer.
    pub fn tiles(&self) -> Option<&Arc<StockReadTiles>> {
        self.tiles.as_ref()
    }

    /// Replay the captured prefix without appending to a candidate's log.
    pub fn holds(&self, source: &StockDistance<'_>) -> bool {
        source.unlogged(|source| {
            self.entries
                .iter()
                .all(|(read, question)| source.answer(question) == *read)
        })
    }
}

impl Default for SourceLog {
    fn default() -> Self {
        Self::bounded(usize::MAX)
    }
}

/// The arguments of one recorded question.
#[derive(Clone, Debug)]
pub(crate) enum Question {
    RoundEnclosure,
    Bounds,
    NearestBoundary(Point3),
    NearestBoundaryBatch(Arc<[Point3]>),
    BoundaryCandidates(Aabb3),
    Contains(Point3),
    ContainsBatch(Arc<[Point3]>),
    OutsideRadius(Point3, f64),
    CylinderSupport(Point3, Unit3),
}

impl SourceLog {
    /// Limit the storage for frozen evidence. Once a question exceeds the
    /// limit the recorder discards its prefix and cannot certify any reads.
    pub fn bounded(max_bytes: usize) -> Self {
        Self(Arc::new(Mutex::new(Recording {
            entries: Vec::new(),
            batch_bytes: 0,
            limit: (max_bytes >= FrozenSourceLog::BASE_BYTES).then_some(max_bytes),
            tiles: None,
        })))
    }

    /// Also keep where each answer is read on the snapshot `tiles` names,
    /// which must be the one the logged source asks. Only a log with no
    /// questions yet can start one.
    pub fn with_tiles(self, tiles: StockReadTiles) -> Self {
        {
            let mut log = self.0.lock().expect("stock source log");
            if log.entries.is_empty() {
                log.tiles = Some(tiles);
            }
        }
        self
    }

    fn record(
        &self,
        batch_bytes: usize,
        read: impl FnOnce() -> Entry,
        footprint: impl FnOnce(&mut StockReadTiles) -> bool,
    ) {
        let mut log = self.0.lock().expect("stock source log");
        let Some(limit) = log.limit else { return };
        if log.tiles.as_mut().is_some_and(|tiles| !footprint(tiles)) {
            log.tiles = None;
        }
        let batch_total = log.batch_bytes.saturating_add(batch_bytes);
        let max_entries = limit
            .saturating_sub(FrozenSourceLog::BASE_BYTES)
            .saturating_sub(batch_total)
            / size_of::<Entry>();
        if log.entries.len() >= max_entries {
            log.entries = Vec::new();
            log.batch_bytes = 0;
            log.limit = None;
            return;
        }
        // Bound the recording vector's spare capacity too. A new batch can
        // consume some of the budget previously available for that capacity.
        if log.entries.capacity() > max_entries {
            log.entries.shrink_to(max_entries);
        }
        if log.entries.len() == log.entries.capacity() {
            let len = log.entries.len();
            let capacity = len.saturating_mul(2).max(4).min(max_entries);
            log.entries.reserve_exact(capacity - len);
        }
        log.entries.push(read());
        log.batch_bytes = batch_total;
    }

    pub(super) fn invalidate(&self) {
        let mut log = self.0.lock().expect("stock source log");
        log.limit = None;
        log.entries = Vec::new();
        log.batch_bytes = 0;
        log.tiles = None;
    }

    /// Snapshot completed reads unless over budget or interrupted.
    pub fn freeze(&self) -> Option<FrozenSourceLog> {
        let log = self.0.lock().expect("stock source log");
        log.limit?;
        Some(FrozenSourceLog {
            entries: log.entries.as_slice().into(),
            batch_bytes: log.batch_bytes,
            tiles: log.tiles.clone().map(Arc::new),
        })
    }

    /// The completed questions and answers, in order. An over-budget log is empty.
    pub fn reads(&self) -> Vec<SourceRead> {
        self.0
            .lock()
            .expect("stock source log")
            .entries
            .iter()
            .map(|(read, _)| read.clone())
            .collect()
    }

    /// Whether `source` answers every question recorded so far as before.
    pub fn holds(&self, source: &StockDistance<'_>) -> bool {
        self.freeze().is_some_and(|log| log.holds(source))
    }
}

pub(crate) fn round_bits((a, b, radius): (Point3, Point3, f64)) -> ([u64; 3], [u64; 3], u64) {
    (point_bits(a), point_bits(b), radius.to_bits())
}

pub(crate) fn point_bits(point: Point3) -> [u64; 3] {
    point.to_array().map(f64::to_bits)
}

pub(crate) fn box_bits(bounds: Aabb3) -> [u64; 6] {
    let [a, b, c] = point_bits(bounds.min);
    let [d, e, f] = point_bits(bounds.max);
    [a, b, c, d, e, f]
}

pub(crate) fn points_digest(points: &[Point3]) -> Digest {
    let mut hash = Hash128::default();
    for point in points {
        hash.words(point_bits(*point));
    }
    hash.finish()
}

/// Hashes visited triangles in order, then the outcome of the visit.
#[derive(Default)]
pub(crate) struct TriangleDigest(Hash128);

impl TriangleDigest {
    pub(crate) fn visit(&mut self, triangle: &BoundaryTriangle) {
        // One write per triangle: nine coordinates, then the face.
        let mut bytes = [0; 80];
        let coordinates = triangle.vertices.into_iter().flat_map(point_bits);
        for (slot, bits) in bytes.chunks_exact_mut(8).zip(coordinates) {
            slot.copy_from_slice(&bits.to_le_bytes());
        }
        // No face is told apart from every face a mesh can name.
        let face = triangle.face_id.map_or(u64::MAX, |face| u64::from(face.0));
        bytes[72..].copy_from_slice(&face.to_le_bytes());
        self.0.update(&bytes);
    }

    pub(crate) fn finish(mut self, result: &Result<(), ContactError>) -> Digest {
        if let Err(error) = result {
            self.0.update(error.to_string().as_bytes());
        }
        self.0.finish()
    }
}

impl StockDistance<'_> {
    /// Record every question asked of this source and its clones in `log`.
    /// Answers are unchanged.
    pub fn logged(mut self, log: SourceLog) -> Self {
        self.log = Some(log);
        self
    }

    /// Record a question, its answer and where on the snapshot it was read.
    pub(crate) fn record(
        &self,
        read: impl FnOnce() -> (SourceRead, Question),
        footprint: impl FnOnce(&mut StockReadTiles) -> bool,
    ) {
        if let Some(log) = &self.log {
            log.record(0, read, footprint);
        }
    }

    pub(crate) fn record_batch(
        &self,
        points: &[Point3],
        read: impl FnOnce() -> (SourceRead, Question),
        footprint: impl FnOnce(&mut StockReadTiles) -> bool,
    ) {
        if let Some(log) = &self.log {
            log.record(ARC_HEADER + size_of_val(points), read, footprint);
        }
    }

    fn unlogged<T>(&self, ask: impl FnOnce(&Self) -> T) -> T {
        let source = Self {
            log: None,
            ..self.clone()
        };
        ask(&source)
    }

    fn answer(&self, question: &Question) -> SourceRead {
        match question {
            Question::RoundEnclosure => {
                SourceRead::RoundEnclosure(self.round_enclosure().map(round_bits))
            }
            Question::Bounds => SourceRead::Bounds(self.bounds().map(box_bits)),
            Question::NearestBoundary(point) => SourceRead::NearestBoundary {
                point: point_bits(*point),
                nearest: self
                    .nearest_boundary(*point)
                    .map(|hit| point_bits(hit.point)),
            },
            Question::NearestBoundaryBatch(points) => SourceRead::NearestBoundaryBatch {
                points: points_digest(points),
                nearest: nearest_digest(&self.nearest_boundary_batch(points)),
            },
            Question::BoundaryCandidates(bounds) => {
                let mut digest = TriangleDigest::default();
                let result = self.boundary_candidates(bounds, &mut |triangle| {
                    digest.visit(&triangle);
                });
                SourceRead::BoundaryCandidates {
                    bounds: box_bits(*bounds),
                    triangles: digest.finish(&result),
                }
            }
            Question::Contains(point) => SourceRead::Contains {
                point: point_bits(*point),
                inside: self.contains(*point),
            },
            Question::ContainsBatch(points) => SourceRead::ContainsBatch {
                points: points_digest(points),
                inside: inside_digest(&self.contains_batch(points)),
            },
            Question::OutsideRadius(point, distance) => SourceRead::OutsideRadius {
                point: point_bits(*point),
                distance: distance.to_bits(),
                radius: self.outside_radius(*point, *distance).to_bits(),
            },
            Question::CylinderSupport(origin, direction) => SourceRead::CylinderSupport {
                origin: point_bits(*origin),
                direction: point_bits(direction.get()),
                support: self.cylinder_support(*origin, *direction).map(f64::to_bits),
            },
        }
    }
}

pub(crate) fn nearest_digest(nearest: &[Option<chipwise_contact::BoundaryPoint>]) -> Digest {
    let mut hash = Hash128::default();
    for hit in nearest {
        match hit {
            Some(hit) => {
                hash.update(&[1]);
                hash.words(point_bits(hit.point));
            }
            None => hash.update(&[0]),
        }
    }
    hash.finish()
}

pub(crate) fn inside_digest(inside: &[bool]) -> Digest {
    let mut hash = Hash128::default();
    let flags: Vec<u8> = inside.iter().map(|&inside| u8::from(inside)).collect();
    hash.update(&flags);
    hash.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_geom::FaceId;

    fn triangle(x: f64, face: Option<u32>) -> BoundaryTriangle {
        BoundaryTriangle {
            vertices: [
                Point3::new(x, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
            ],
            face_id: face.map(FaceId),
        }
    }

    fn digest(triangles: &[BoundaryTriangle]) -> Digest {
        let mut digest = TriangleDigest::default();
        for triangle in triangles {
            digest.visit(triangle);
        }
        digest.finish(&Ok(()))
    }

    #[test]
    fn a_triangle_digest_follows_every_bit_and_the_order_of_the_visit() {
        let [a, b] = [triangle(0.0, None), triangle(0.5, None)];
        assert_eq!(digest(&[a, b]), digest(&[a, b]));
        assert_ne!(digest(&[a, b]), digest(&[b, a]));
        assert_ne!(digest(&[a]), digest(&[a, a]));
        assert_ne!(digest(&[a]), digest(&[triangle(f64::EPSILON, None)]));
        assert_ne!(digest(&[a]), digest(&[triangle(-0.0, None)]));
        assert_ne!(digest(&[a]), digest(&[triangle(0.0, Some(0))]));
        assert_ne!(
            digest(&[triangle(0.0, Some(0))]),
            digest(&[triangle(0.0, Some(1))])
        );
        // The two lanes are keyed apart.
        let [first, second] = digest(&[a]);
        assert_ne!(first, second);
    }
}
