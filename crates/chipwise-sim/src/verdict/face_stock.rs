//! Stock the program leaves on each face of the part.
//!
//! Cell classification sees leftover only where a cell centre lies in it,
//! so on a coarse grid a skin thinner than a pitch can go unseen. Each
//! dexel ray records exactly where the stock ends, and the part's own
//! crossings of the ray say where the part is. A stretch of an uncut run
//! outside the part is stock the program left: its length is exact along
//! the ray for constant-axis moves, and the face nearest its deepest point
//! is the face it was left on. A hole never drilled is found this way too,
//! though none of its stock lies over a face. Lateral resolution is the ray
//! spacing.

use std::{collections::BTreeMap, sync::atomic::AtomicBool};

use chipwise_dexel::part::SurfaceHit;
use chipwise_geom::array::Point;
use rayon::prelude::*;

use super::{Simulation, UNCUT, axes, check_canceled};

/// The stock standing on one face of the part when the program ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceStock {
    pub face: usize,
    /// How thick the stock over the face is at its thickest, in mm. For a
    /// face with stock only past its edges, how far that reaches.
    pub max_mm: f64,
    /// Where the stock is furthest from the part.
    pub at: Point,
    /// Area of the stock, in mm²: the largest of its shadows along the
    /// three ray directions.
    pub area_mm2: f64,
}

/// A stretch of stock along a ray shorter than this is the ray grazing a
/// surface, not stock.
const MIN_LENGTH_MM: f64 = 1e-6;

#[derive(Clone, Copy, Default)]
struct Tally {
    /// The deepest stock over the face, and the deepest that lies past its
    /// edges only: stock in a corner of the blank is further from the part
    /// than any face keeps.
    deepest: [(f64, Point); 2],
    // Each ray contributes at most its live intervals plus its target
    // crossing pairs. The grid caps the ray count per axis at 2048²,
    // and each ray's intervals and crossings must fit addressable slices.
    stretches: [u128; 3],
}

impl Tally {
    fn see(&mut self, over: bool, distance: f64, at: Point) {
        let seen = &mut self.deepest[usize::from(!over)];
        // The same witness whatever order the rays are folded in.
        if distance > seen.0 || (distance == seen.0 && at < seen.1) {
            *seen = (distance, at);
        }
    }

    fn witness(&self) -> (f64, Point) {
        let [over, past] = self.deepest;
        if over.0 > 0.0 { over } else { past }
    }
}

impl Simulation {
    /// The faces that keep stock, by face number. `beyond` is the thickness
    /// a face is meant to keep (its allowance and the tolerance); only stock
    /// further than that from the part counts, and it counts for the face
    /// nearest to it. `excused` leaves a point out, for material no cutter
    /// could take.
    pub fn face_stock(
        &self,
        beyond: impl Fn(usize) -> f64 + Sync,
        excused: impl Fn(Point, &SurfaceHit) -> bool + Sync,
        canceled: &AtomicBool,
    ) -> Result<Vec<FaceStock>, String> {
        let Some(part) = &self.part else {
            return Ok(Vec::new());
        };
        let grid = self.grid();
        let mut faces = BTreeMap::<usize, Tally>::new();
        for axis in 0..3 {
            check_canceled(canceled)?;
            let (u, v) = axes(axis);
            let step = grid.pitch[axis];
            let found = (0..grid.dims[u] * grid.dims[v])
                .into_par_iter()
                .fold(BTreeMap::<usize, Tally>::new, |mut faces, slot| {
                    let mut uncut = self
                        .runs(axis, slot)
                        .filter(|run| run.source == UNCUT)
                        .peekable();
                    if uncut.peek().is_none() {
                        return faces;
                    }
                    let mut point = [0.0; 3];
                    point[u] = grid.coordinate(u, slot % grid.dims[u]);
                    point[v] = grid.coordinate(v, slot / grid.dims[u]);
                    let crossings = part.crossings_along(axis, [point[u], point[v]]);
                    // An open line cannot say what is inside the part.
                    if !crossings.len().is_multiple_of(2) {
                        return faces;
                    }
                    for run in uncut {
                        // The stretches of the run between the part's spans.
                        let mut from = run.range.low;
                        let spans = crossings.as_chunks::<2>().0.iter().copied();
                        for [enter, leave] in spans.chain([[f64::INFINITY; 2]]) {
                            let to = run.range.high.min(enter);
                            if to - from > MIN_LENGTH_MM {
                                // The stretch counts for the face under
                                // its deepest point, looked for at each end
                                // and every pitch between. A point over a
                                // face is preferred to one past a face's
                                // edge, where two faces are equally near
                                // and may keep different amounts.
                                let count = ((to - from) / step).ceil().clamp(1.0, 64.0);
                                let deepest = (0..=count as usize)
                                    .filter_map(|index| {
                                        point[axis] = from + (to - from) * index as f64 / count;
                                        let hit = part.nearest_surface(point)?;
                                        (!excused(point, &hit)).then_some((point, hit))
                                    })
                                    .max_by(|a, b| {
                                        over_face(a.0, &a.1)
                                            .cmp(&over_face(b.0, &b.1))
                                            .then(a.1.distance.total_cmp(&b.1.distance))
                                    })
                                    .filter(|(_, hit)| hit.distance > beyond(hit.face));
                                if let Some((at, hit)) = deepest {
                                    let tally = faces.entry(hit.face).or_default();
                                    tally.stretches[axis] += 1;
                                    tally.see(over_face(at, &hit), hit.distance, at);
                                }
                            }
                            from = from.max(leave);
                            if from >= run.range.high {
                                break;
                            }
                        }
                    }
                    faces
                })
                .reduce(BTreeMap::new, merge);
            faces = merge(faces, found);
        }
        Ok(faces
            .into_iter()
            .map(|(face, tally)| {
                let (max_mm, at) = tally.witness();
                FaceStock {
                    face,
                    max_mm,
                    at,
                    // Counting before scaling gives every parallel fold
                    // the same area, including a face on the reporting threshold.
                    area_mm2: tally
                        .stretches
                        .into_iter()
                        .enumerate()
                        .filter(|(_, count)| *count != 0)
                        .map(|(axis, count)| {
                            let (u, v) = axes(axis);
                            count as f64 * (grid.pitch[u] * grid.pitch[v])
                        })
                        .fold(0.0, f64::max),
                }
            })
            .collect())
    }
}

/// Whether a point lies over the face nearest to it, not past its edge.
fn over_face(point: Point, hit: &SurfaceHit) -> bool {
    let along: f64 = (0..3)
        .map(|i| (point[i] - hit.point[i]) * hit.normal[i])
        .sum();
    along.abs() >= 0.95 * hit.distance
}

fn merge(mut into: BTreeMap<usize, Tally>, from: BTreeMap<usize, Tally>) -> BTreeMap<usize, Tally> {
    for (face, tally) in from {
        let entry = into.entry(face).or_default();
        for axis in 0..3 {
            entry.stretches[axis] += tally.stretches[axis];
        }
        for (over, (distance, at)) in [true, false].into_iter().zip(tally.deepest) {
            if distance > 0.0 {
                entry.see(over, distance, at);
            }
        }
    }
    into
}
