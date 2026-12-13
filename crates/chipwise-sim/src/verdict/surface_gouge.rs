//! Exact-depth gouges along the stock's dexel rays.
//!
//! Cell classification judges each cell at its centre, so on a coarse grid
//! a removal that ends less than a pitch inside the part is seen only when a
//! centre happens to lie in it. Each dexel ray records exactly where removal
//! ends. Where a removed interval overlaps the part along a ray, the true
//! surface distance at the ends and middle of the overlap bounds its depth.
//! Lateral resolution is still the ray spacing; depth is exact for
//! constant-axis moves, whose fixed-axis slab sweep is the cutter's own.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::atomic::AtomicBool,
};

use chipwise_geom::array::Point;
use rayon::prelude::*;

use super::{
    Block, Judged, REPLAY_TILE, Region, RegionKind, Simulation, UNCUT, VerdictBlock, VerdictStore,
    axes, check_canceled,
};
use chipwise_dexel::part::PartMesh;

/// Replayed curves are chords within 0.01 mm of the true path (the motion
/// sampler's chord tolerance), so a depth that small cannot be told from
/// replay error.
const REPLAY_CHORD_MM: f64 = 0.01;

/// The deepest point where one removed interval overlaps the part.
#[derive(Clone, Copy, Debug)]
pub(super) struct SurfaceGouge {
    pub point: Point,
    /// Distance inside the part, after authorized removal, in mm.
    pub depth: f64,
    /// Closest part face, for face-scoped metrics.
    pub face: usize,
    /// Index of the removing sweep.
    pub sweep: u32,
    /// Length of the overlap along its ray, in mm.
    pub length: f64,
    /// The ray's axis.
    pub axis: usize,
}

impl Simulation {
    /// Gouges deeper than `tolerance` measured along the dexel rays. Results
    /// already inside a cell-classified gouge region add only their depth.
    #[cfg(test)]
    pub(super) fn find_surface_gouges(
        &mut self,
        part: &PartMesh,
        tolerance: f64,
        canceled: &AtomicBool,
    ) -> Result<(), String> {
        self.find_surface_gouges_keeping(part, tolerance, canceled, None, &mut Vec::new())
    }

    /// Each ray reads one tile only. Its order name includes operation,
    /// sweep numbering and rotary/contact flags. Read the current clock
    /// when forming regions, so a feed edit can keep every depth.
    pub(super) fn find_surface_gouges_keeping(
        &mut self,
        part: &PartMesh,
        tolerance: f64,
        canceled: &AtomicBool,
        store: Option<&dyn VerdictStore>,
        judged: &mut Vec<Judged>,
    ) -> Result<(), String> {
        use sha2::{Digest, Sha256};
        let grid = self.grid();
        let (low, high) = part.bounds();
        let prefix =
            store.and_then(|_| self.verdict_prefix(Some(part.surface_fingerprint()), tolerance));
        let tolerance = tolerance + REPLAY_CHORD_MM;
        let mut gouges = Vec::new();
        for axis in 0..3 {
            check_canceled(canceled)?;
            let (u, v) = axes(axis);
            let [nu, nv] = [u, v].map(|i| grid.dims[i].div_ceil(REPLAY_TILE));
            let blocks = (0..nu * nv)
                .into_par_iter()
                .map(|id| {
                    check_canceled(canceled)?;
                    let tile = [id % nu, id / nu];
                    let key = prefix.and_then(|prefix| {
                        let mut hash = Sha256::new();
                        hash.update(b"surface tile");
                        hash.update(prefix);
                        hash.update(self.tile_order(axis, tile)?);
                        Some(hash.finalize().into())
                    });
                    if let Some(hit) = key.as_ref().and_then(|key| store?.lookup(key)) {
                        return Ok((hit, None));
                    }
                    let [a, b] = tile.map(|n| n * REPLAY_TILE);
                    let mut points = Vec::new();
                    for j in b..(b + REPLAY_TILE).min(grid.dims[v]) {
                        for i in a..(a + REPLAY_TILE).min(grid.dims[u]) {
                            let at = [grid.coordinate(u, i), grid.coordinate(v, j)];
                            if at[0] < low[u]
                                || at[0] > high[u]
                                || at[1] < low[v]
                                || at[1] > high[v]
                            {
                                continue;
                            }
                            let index = i + j * grid.dims[u];
                            points.extend(
                                self.ray_gouges(
                                    part,
                                    axis,
                                    index,
                                    at,
                                    [low[axis], high[axis]],
                                    tolerance,
                                )
                                .into_iter()
                                .map(|g| (index, g)),
                            );
                        }
                    }
                    Ok::<_, String>((
                        std::sync::Arc::new(VerdictBlock(Block::Surface(points.into()))),
                        key,
                    ))
                })
                .collect::<Result<Vec<_>, _>>()?;
            // Match the uncached ray order exactly, including ties on a ray.
            let mut found = Vec::new();
            for (block, key) in blocks {
                let Block::Surface(points) = &block.0 else {
                    unreachable!("surface block")
                };
                found.extend_from_slice(points);
                if let Some(key) = key {
                    judged.push((key, block));
                }
            }
            found.sort_by_key(|(index, _)| *index);
            gouges.extend(found.into_iter().map(|(_, g)| g));
        }
        for gouge in &gouges {
            self.final_deviation.observe_gouge_depth(gouge.depth);
        }
        let regions = self.surface_regions(&gouges);
        self.regions.extend(regions);
        self.surface_gouges = gouges;
        self.summarize_regions();
        Ok(())
    }

    fn ray_gouges(
        &self,
        part: &PartMesh,
        axis: usize,
        index: usize,
        at: [f64; 2],
        span: [f64; 2],
        tolerance: f64,
    ) -> Vec<SurfaceGouge> {
        let (u, v) = axes(axis);
        let removed: Vec<_> = self
            .runs(axis, index)
            .filter(|interval| {
                interval.source != UNCUT
                    && interval.range.high > span[0]
                    && interval.range.low < span[1]
                    && {
                        // A fixed-axis slab sweep is exact only while the
                        // tool axis holds still. Rotary moves keep the cell
                        // classification alone.
                        let removal = self.removal(interval.source);
                        !removal.is_contact() && !removal.is_rotary()
                    }
            })
            .collect();
        if removed.is_empty() {
            return Vec::new();
        }
        let crossings = part.crossings_along(axis, at);
        // An open line cannot say what is inside; its cells still decide.
        if !crossings.len().is_multiple_of(2) {
            return Vec::new();
        }
        let point = |coordinate: f64| {
            let mut point = [0.0; 3];
            point[axis] = coordinate;
            point[u] = at[0];
            point[v] = at[1];
            point
        };
        let mut found = Vec::new();
        for interval in removed {
            let removal = self.removal(interval.source);
            for inside in crossings.as_chunks::<2>().0 {
                let from = interval.range.low.max(inside[0]);
                let to = interval.range.high.min(inside[1]);
                // A cutter reaches into the part from outside it, so the
                // removal along a ray through its deepest point continues
                // to the part's surface. Removal that starts and ends
                // inside the part on this ray is a single-ray sliver, which
                // cell classification also outvotes, or a gouge another
                // ray direction crosses from the surface.
                let reaches_surface =
                    interval.range.low <= inside[0] || interval.range.high >= inside[1];
                if to <= from || !reaches_surface {
                    continue;
                }
                let deepest = [from, from.midpoint(to), to]
                    .into_iter()
                    .map(|coordinate| {
                        let point = point(coordinate);
                        let (distance, face) = part.distance_and_face(point);
                        (
                            distance.min(self.authorized_distance(removal, point)),
                            face,
                            point,
                        )
                    })
                    .max_by(|a, b| a.0.total_cmp(&b.0));
                if let Some((depth, face, point)) = deepest
                    && depth > tolerance
                {
                    found.push(SurfaceGouge {
                        point,
                        depth,
                        face,
                        sweep: interval.source,
                        length: to - from,
                        axis,
                    });
                }
            }
        }
        found
    }

    /// Group ray gouges that no cell region reports into regions, by the
    /// operation that cut them and by touching cells.
    fn surface_regions(&self, gouges: &[SurfaceGouge]) -> Vec<Region> {
        let grid = self.grid();
        let reported = |point: Point| {
            self.regions.iter().any(|region| {
                region.kind == RegionKind::Gouge
                    && (0..3).all(|i| {
                        point[i] >= region.min[i] - grid.pitch[i]
                            && point[i] <= region.max[i] + grid.pitch[i]
                    })
            })
        };
        let cell = |point: Point| -> [usize; 3] {
            std::array::from_fn(|i| {
                (((point[i] - grid.min[i]) / grid.pitch[i]).floor().max(0.0) as usize)
                    .min(grid.dims[i] - 1)
            })
        };
        let mut by_cell: BTreeMap<(Option<usize>, [usize; 3]), Vec<&SurfaceGouge>> =
            BTreeMap::new();
        for gouge in gouges.iter().filter(|gouge| !reported(gouge.point)) {
            let op = self.removal(gouge.sweep).op();
            by_cell
                .entry((op, cell(gouge.point)))
                .or_default()
                .push(gouge);
        }
        let mut unvisited: BTreeSet<_> = by_cell.keys().copied().collect();
        let mut regions = Vec::new();
        while let Some(start) = unvisited.pop_first() {
            let (op, _) = start;
            let mut members = Vec::new();
            let mut queue = vec![start];
            while let Some(key) = queue.pop() {
                members.extend(by_cell[&key].iter().copied());
                let [x, y, z] = key.1;
                for dx in x.saturating_sub(1)..=x + 1 {
                    for dy in y.saturating_sub(1)..=y + 1 {
                        for dz in z.saturating_sub(1)..=z + 1 {
                            let neighbour = (op, [dx, dy, dz]);
                            if unvisited.remove(&neighbour) {
                                queue.push(neighbour);
                            }
                        }
                    }
                }
            }
            regions.push(self.surface_region(&members));
        }
        regions
    }

    fn surface_region(&self, members: &[&SurfaceGouge]) -> Region {
        let grid = self.grid();
        let deepest = members
            .iter()
            .max_by(|a, b| a.depth.total_cmp(&b.depth))
            .expect("a region has members");
        let min = std::array::from_fn(|i| {
            members
                .iter()
                .map(|gouge| gouge.point[i])
                .fold(f64::INFINITY, f64::min)
        });
        let max = std::array::from_fn(|i| {
            members
                .iter()
                .map(|gouge| gouge.point[i])
                .fold(f64::NEG_INFINITY, f64::max)
        });
        let removal = self.removal(deepest.sweep);
        // Each ray stands for its cross-section of the grid; three ray
        // directions see the same material.
        let volume_mm3 = members
            .iter()
            .map(|gouge| {
                let (u, v) = axes(gouge.axis);
                gouge.length * grid.pitch[u] * grid.pitch[v]
            })
            .sum::<f64>()
            / 3.0;
        Region {
            kind: RegionKind::Gouge,
            min,
            max,
            location: deepest.point,
            max_mm: deepest.depth,
            volume_mm3,
            t: removal.time_at(deepest.point),
            line: removal.line(),
            source: removal.source(),
            op: removal.op(),
            fingerprint: surface_fingerprint(min, max, deepest.depth),
        }
    }
}

fn surface_fingerprint(min: Point, max: Point, depth: f64) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    let mut add = |value: u64| {
        for byte in value.to_le_bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
    };
    add(3);
    for value in min.into_iter().chain(max).chain([depth]) {
        add((value * 10_000.0).round() as i64 as u64);
    }
    format!("{hash:016x}")
}
