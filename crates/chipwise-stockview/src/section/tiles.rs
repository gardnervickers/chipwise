//! Exact chart samples carried across dexel commits. Contour connections,
//! edge refinement and region assembly still run in canonical lattice order.
use super::{Grid2, PlaneFrame, Point2, frame_key};
use crate::{Key, commit::read_tiles::plane_bounds};
use chipwise_dexel::stock::planning::{RayChanges, TileStore};
use chipwise_geom::{Aabb2, Aabb3};
use rayon::prelude::*;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

const SIDE: usize = 32;
// At most 8M centre samples in retained charts per snapshot (1 MiB of
// material bits), plus one fixed-size footprint and slot per 1,024 samples.
const TILE_LIMIT: usize = 8192;
const CHART_LIMIT: usize = 16;

#[derive(Clone, Copy)]
pub(super) enum Query {
    Bitmap,
    Plane,
    Above,
}

#[derive(Default)]
pub(crate) struct Charts(Mutex<BTreeMap<Key, Arc<Chart>>>);

struct Chart {
    count: usize,
    tiles: TileStore<Patch>,
}

struct Patch {
    rows: [u32; SIDE],
    bounds: Aabb3,
}

impl Charts {
    pub(crate) fn has_entries(&self) -> bool {
        !self.0.lock().unwrap_or_else(|p| p.into_inner()).is_empty()
    }

    pub(crate) fn successor(&self, changed: &RayChanges) -> Self {
        let charts = self.0.lock().unwrap_or_else(|p| p.into_inner()).clone();
        Self(Mutex::new(
            charts
                .into_iter()
                .filter_map(|(key, chart)| {
                    let mut dirty = Vec::with_capacity(chart.count);
                    for i in 0..chart.count {
                        dirty.push(chart.tiles.get(i).is_none_or(|patch| {
                            changed.intersects(
                                patch.bounds.min.to_array(),
                                patch.bounds.max.to_array(),
                            )
                        }));
                    }
                    dirty.contains(&false).then(|| {
                        (
                            key,
                            Arc::new(Chart {
                                count: chart.count,
                                tiles: chart.tiles.successor(|i| dirty[i]),
                            }),
                        )
                    })
                })
                .collect(),
        ))
    }

    pub(super) fn sample(
        &self,
        query: Query,
        frame: &PlaneFrame,
        grid: Grid2,
        point: impl Fn(usize, usize) -> Point2 + Sync,
        sample: impl Fn(Point2) -> bool + Sync,
        valid: impl Fn() -> bool,
    ) -> Option<Vec<bool>> {
        let pad = if matches!(query, Query::Bitmap) { 0 } else { 2 };
        let [width, height] = grid.dimensions().map(|n| n + pad);
        let cols = width.div_ceil(SIDE);
        let count = cols * height.div_ceil(SIDE);
        if count > TILE_LIMIT {
            return None;
        }
        // Check the extrema of the actual sample positions, including the
        // padding. Unsupported frame rotations keep the original sampler.
        plane_bounds(
            frame,
            Aabb2 {
                min: point(0, 0),
                max: point(width - 1, height - 1),
            },
        )?;
        let mut key = frame_key(frame);
        key.push(query as u64);
        key.extend(grid.key());
        let existing = self
            .0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&key)
            .cloned();
        let chart = existing.unwrap_or_else(|| {
            Arc::new(Chart {
                count,
                tiles: TileStore::new(count),
            })
        });
        // Publish successful samples only. If a stock query fails, the
        // caller reports it through the same path as an uncached sample.
        let fresh: Vec<_> = (0..count)
            .into_par_iter()
            .map(|i| {
                if chart.tiles.get(i).is_some() {
                    return None;
                }
                let (x0, y0) = (i % cols * SIDE, i / cols * SIDE);
                let (x1, y1) = ((x0 + SIDE).min(width), (y0 + SIDE).min(height));
                let domain = Aabb2 {
                    min: point(x0, y0),
                    max: point(x1 - 1, y1 - 1),
                };
                let (mut bounds, axis, _) =
                    plane_bounds(frame, domain).expect("supported finite chart");
                if matches!(query, Query::Above) {
                    bounds.min[axis] = f64::NEG_INFINITY;
                    bounds.max[axis] = f64::INFINITY;
                }
                let mut rows = [0; SIDE];
                for y in y0..y1 {
                    for x in x0..x1 {
                        rows[y - y0] |= u32::from(sample(point(x, y))) << (x - x0);
                    }
                }
                Some(Patch { rows, bounds })
            })
            .collect();
        if !valid() {
            return None;
        }
        for (i, patch) in fresh.into_iter().enumerate() {
            if let Some(patch) = patch {
                chart.tiles.get_or_init(i, || patch);
            }
        }
        let mut material = vec![false; width * height];
        material
            .par_chunks_mut(width)
            .enumerate()
            .for_each(|(y, row)| {
                for (x, chunk) in row.chunks_mut(SIDE).enumerate() {
                    let bits = chart
                        .tiles
                        .get(y / SIDE * cols + x)
                        .expect("every patch sampled")
                        .rows[y % SIDE];
                    for (bit, present) in chunk.iter_mut().enumerate() {
                        *present = bits & (1 << bit) != 0;
                    }
                }
            });
        let mut charts = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if !charts.contains_key(&key) {
            let mut total = charts.values().map(|c| c.count).sum::<usize>() + count;
            while charts.len() >= CHART_LIMIT || total > TILE_LIMIT {
                total -= charts.pop_first().expect("chart fits by itself").1.count;
            }
            charts.insert(key, chart);
        }
        Some(material)
    }
}
