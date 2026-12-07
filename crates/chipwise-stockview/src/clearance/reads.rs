//! The questions clearance queries ask of remaining stock, with their answers.
//!
//! A logged [StockDistance] records every question its [DistanceSource]
//! methods are asked and the exact answer. Another snapshot that gives the
//! same answer to each question is indistinguishable to whatever asked them.
//! Answers are compared bit for bit; large ones are kept as a SHA-256 of
//! their bits.

use std::sync::{Arc, Mutex};

use chipwise_contact::{BoundaryTriangle, ContactError, DistanceSource};
use chipwise_geom::{Aabb3, Point3, Unit3};
use sha2::{Digest, Sha256};

use super::StockDistance;

type Digest32 = [u8; 32];

/// One question asked of remaining stock and its answer, in bits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceRead {
    Bounds(Option<[u64; 6]>),
    NearestBoundary {
        point: [u64; 3],
        nearest: Option<[u64; 3]>,
    },
    NearestBoundaryBatch {
        points: Digest32,
        nearest: Digest32,
    },
    BoundaryCandidates {
        bounds: [u64; 6],
        triangles: Digest32,
    },
    Contains {
        point: [u64; 3],
        inside: bool,
    },
    ContainsBatch {
        points: Digest32,
        inside: Digest32,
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
#[derive(Clone, Default)]
pub struct SourceLog(Arc<Mutex<Vec<(SourceRead, Question)>>>);

/// The arguments of one recorded question.
#[derive(Clone, Debug)]
pub(crate) enum Question {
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
    pub(crate) fn push(&self, read: SourceRead, question: Question) {
        self.0
            .lock()
            .expect("stock source log")
            .push((read, question));
    }

    /// The questions asked so far, in order, with their answers.
    pub fn reads(&self) -> Vec<SourceRead> {
        self.questions().into_iter().map(|(read, _)| read).collect()
    }

    /// Whether `source` answers every question recorded so far as before.
    pub fn holds(&self, source: &StockDistance<'_>) -> bool {
        self.questions()
            .into_iter()
            .all(|(read, question)| source.unlogged(|source| source.answer(&question)) == read)
    }

    fn questions(&self) -> Vec<(SourceRead, Question)> {
        self.0.lock().expect("stock source log").clone()
    }
}

pub(crate) fn point_bits(point: Point3) -> [u64; 3] {
    point.to_array().map(f64::to_bits)
}

pub(crate) fn box_bits(bounds: Aabb3) -> [u64; 6] {
    let [a, b, c] = point_bits(bounds.min);
    let [d, e, f] = point_bits(bounds.max);
    [a, b, c, d, e, f]
}

pub(crate) fn points_digest(points: &[Point3]) -> Digest32 {
    let mut hash = Sha256::new();
    for point in points {
        for bits in point_bits(*point) {
            hash.update(bits.to_le_bytes());
        }
    }
    hash.finalize().into()
}

/// Hashes visited triangles in order, then the outcome of the visit.
#[derive(Default)]
pub(crate) struct TriangleDigest(Sha256);

impl TriangleDigest {
    pub(crate) fn visit(&mut self, triangle: &BoundaryTriangle) {
        for vertex in triangle.vertices {
            for bits in point_bits(vertex) {
                self.0.update(bits.to_le_bytes());
            }
        }
        match triangle.face_id {
            Some(face) => self.0.update(face.0.to_le_bytes()),
            None => self.0.update([0xff]),
        }
    }

    pub(crate) fn finish(mut self, result: &Result<(), ContactError>) -> Digest32 {
        if let Err(error) = result {
            self.0.update(error.to_string().as_bytes());
        }
        self.0.finalize().into()
    }
}

impl StockDistance<'_> {
    /// Record every question asked of this source and its clones in `log`.
    /// Answers are unchanged.
    pub fn logged(mut self, log: SourceLog) -> Self {
        self.log = Some(log);
        self
    }

    pub(crate) fn record(&self, read: impl FnOnce() -> (SourceRead, Question)) {
        if let Some(log) = &self.log {
            let (read, question) = read();
            log.push(read, question);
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

pub(crate) fn nearest_digest(nearest: &[Option<chipwise_contact::BoundaryPoint>]) -> Digest32 {
    let mut hash = Sha256::new();
    for hit in nearest {
        match hit {
            Some(hit) => {
                hash.update([1]);
                for bits in point_bits(hit.point) {
                    hash.update(bits.to_le_bytes());
                }
            }
            None => hash.update([0]),
        }
    }
    hash.finalize().into()
}

pub(crate) fn inside_digest(inside: &[bool]) -> Digest32 {
    Sha256::digest(
        inside
            .iter()
            .map(|&inside| u8::from(inside))
            .collect::<Vec<_>>(),
    )
    .into()
}
