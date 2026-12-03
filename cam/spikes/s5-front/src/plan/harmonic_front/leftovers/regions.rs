use std::{cmp::Reverse, collections::BinaryHeap};

use super::{CentreRegion, Neck, Planner, Point, Stage, distance, neighbors};
use crate::plan::field::Field;

const UNREACHED: u32 = u32::MAX;
const COST_PER_CELL: u32 = 1 << 10;

pub(super) struct CentrePatch {
    pub(super) cells: Vec<usize>,
    pub(super) cleared: Vec<usize>,
    pub(super) stock: Vec<usize>,
    pub(super) far: usize,
    pub(super) width: Option<f64>,
}

pub(super) struct CentrePatches {
    pub(super) patches: Vec<CentrePatch>,
    pub(super) labels: Vec<Option<usize>>,
    pub(super) geodesic: Vec<u32>,
}

impl CentrePatches {
    pub(super) fn new(
        planner: &Planner<'_>,
        region: &CentreRegion<'_>,
        neck: Option<Neck>,
    ) -> Self {
        let _timer = planner.profile.measure(Stage::Fields);
        let field = &planner.field;
        let size = field.width * field.height;
        let legal: Vec<_> = (0..size)
            .map(|i| {
                let p = field.index_point(i);
                field.clearance[i] >= -field.pitch
                    && region.contains(p)
                    && !neck.is_some_and(|channel| channel.blocks(p, field.pitch))
                    && planner.legal(p, p)
            })
            .collect();
        let loaded: Vec<_> = legal
            .iter()
            .zip(&field.distance)
            .map(|(&legal, &stock_distance)| legal && stock_distance <= planner.radius)
            .collect();
        let mut labels = vec![None; size];
        let mut patches = Vec::new();
        let mut geodesic = vec![UNREACHED; size];
        let mut queue = BinaryHeap::new();
        for (seed, &loaded) in loaded.iter().enumerate() {
            if !loaded || labels[seed].is_some() {
                continue;
            }
            let label = Some(patches.len());
            let mut cells = vec![seed];
            let mut cleared = Vec::new();
            labels[seed] = label;
            let mut head = 0;
            while let Some(&i) = cells.get(head) {
                for j in neighbors(i, field.width, field.height) {
                    if !legal[j] {
                        continue;
                    }
                    if labels[j].is_none() && field.distance[j] <= planner.radius {
                        labels[j] = label;
                        cells.push(j);
                    } else if field.distance[j] > planner.radius {
                        cleared.push(j);
                        if geodesic[i] == UNREACHED {
                            geodesic[i] = COST_PER_CELL / 2;
                            queue.push(Reverse((geodesic[i], i)));
                        }
                    }
                }
                head += 1;
            }
            cleared.sort_unstable();
            cleared.dedup();
            patches.push(CentrePatch {
                cells,
                cleared,
                stock: Vec::new(),
                far: seed,
                width: None,
            });
        }

        while let Some(Reverse((d, i))) = queue.pop() {
            if d != geodesic[i] {
                continue;
            }
            let label = labels[i];
            for j in neighbors(i, field.width, field.height).filter(|&j| labels[j] == label) {
                relax(&mut geodesic, &mut queue, j, d, COST_PER_CELL);
                // Take the diagonal only through two in-domain orthogonal
                // neighbours. The wave cannot step across an excluded wall.
                if j / field.width == i / field.width {
                    let diagonal =
                        (f64::from(COST_PER_CELL) * std::f64::consts::SQRT_2).round() as u32;
                    for (side, corner) in [
                        (i.checked_sub(field.width), j.checked_sub(field.width)),
                        (Some(i + field.width), Some(j + field.width)),
                    ] {
                        if let (Some(side), Some(corner)) = (side, corner)
                            && labels.get(side) == Some(&label)
                            && labels.get(corner) == Some(&label)
                        {
                            relax(&mut geodesic, &mut queue, corner, d, diagonal);
                        }
                    }
                }
            }
        }

        for patch in &mut patches {
            if let Some(&far) = patch.cells.iter().max_by_key(|&&i| geodesic[i]) {
                patch.far = far;
                patch.width =
                    (geodesic[far] != UNREACHED).then(|| geodesic_distance(field, geodesic[far]));
            }
        }
        if !patches.is_empty() {
            let (distance2, nearest) = field.nearest_raster_sites(&loaded);
            for (i, &remaining) in field.remaining.iter().enumerate() {
                if !remaining || distance2[i] > (planner.radius / field.pitch + 2.0).powi(2) {
                    continue;
                }
                let Some(label) = labels.get(nearest[i]).copied().flatten() else {
                    continue;
                };
                if region.distance(field.index_point(i)) <= planner.radius {
                    patches[label].stock.push(i);
                }
            }
        }
        Self {
            patches,
            labels,
            geodesic,
        }
    }

    pub(super) fn wall_station(&self, field: &Field, label: usize, p: Point) -> bool {
        let Some(i) = field.cell(p) else {
            return false;
        };
        std::iter::once(i)
            .chain(neighbors(i, field.width, field.height))
            .any(|near| {
                self.labels[near] == Some(label)
                    && distance(p, field.index_point(near)) <= 1.5 * field.pitch
            })
    }
}

pub(super) fn geodesic_distance(field: &Field, cost: u32) -> f64 {
    f64::from(cost) * field.pitch / f64::from(COST_PER_CELL)
}

fn relax(
    distances: &mut [u32],
    queue: &mut BinaryHeap<Reverse<(u32, usize)>>,
    next: usize,
    from: u32,
    cost: u32,
) {
    let candidate = from.saturating_add(cost);
    if candidate < distances[next] {
        distances[next] = candidate;
        queue.push(Reverse((candidate, next)));
    }
}
