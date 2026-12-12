//! Chronological replay of prepared moves on shared native ray pages.

use super::*;

pub(super) struct Remaining {
    live_rays: usize,
    volume: OnceLock<f64>,
}

impl Remaining {
    pub(super) fn is_empty(&self) -> bool {
        self.live_rays == 0
    }

    // Preserve the dense replay's floating-point sum and traversal order on
    // demand. Clearance only needs the exact zero test.
    pub(super) fn volume(&self, stock: &SweptStock) -> f64 {
        *self.volume.get_or_init(|| {
            let mut total = 0.0;
            for (axis, rays) in stock.rays.iter().enumerate() {
                let area = ray_area(stock.grid, axis);
                for ray in rays.iter() {
                    for interval in ray.intervals.iter().filter(|r| r.source == UNCUT) {
                        total += (interval.range.high - interval.range.low) * area;
                    }
                }
            }
            total
        })
    }
}

fn has_live_volume(ray: &Ray, area: f64) -> bool {
    let positive = |range: Range| (range.high - range.low) * area > 0.0;
    ray.material.is_some_and(|material| {
        positive(material)
            && match ray.live_check {
                // The one live interval is the envelope.
                LiveCheck::Envelope => true,
                LiveCheck::Slots(slots) => slots.into_iter().any(|slot| {
                    ray.intervals
                        .get(usize::from(slot))
                        .is_some_and(|interval| positive(interval.range))
                }),
                LiveCheck::Search => ray
                    .intervals
                    .filtered(|source| source == UNCUT)
                    .any(|interval| positive(interval.range)),
            }
    })
}

pub(super) fn continue_rays(
    predecessor: &PlanningStock,
    totals: &mut ReplayTotals<'_>,
    tiles: Option<&CutTiles>,
) -> Result<([ReplayVec<Ray>; 3], Remaining), String> {
    let stock = &predecessor.stock;
    let grid = stock.grid;
    let live_rays = predecessor.sparse_remaining.as_ref().map_or_else(
        || {
            stock
                .rays
                .iter()
                .enumerate()
                .map(|(axis, rays)| {
                    let area = ray_area(grid, axis);
                    rays.iter().filter(|ray| has_live_volume(ray, area)).count()
                })
                .sum()
        },
        |summary| summary.live_rays,
    );
    let mut remaining = Remaining {
        live_rays,
        volume: OnceLock::new(),
    };

    // Each worker reads the same predecessor and owns one projected grid.
    // Merge in original axis and ray order, independent of worker count.
    let reuse = tiles.and_then(|tiles| Some((tiles, cut_tiles::sweeps_key(grid, totals.sweeps)?)));
    let gather = |axis| match &reuse {
        Some((tiles, commit)) => cut_tiles::changed_rays(
            tiles,
            commit,
            grid,
            axis,
            &stock.rays[axis],
            totals.sweeps,
            totals.offset,
        ),
        None => changed_rays(
            grid,
            axis,
            &stock.rays[axis],
            totals.sweeps,
            totals.offset,
            &[],
        ),
    };
    let (x, (y, z)) = if rayon::current_num_threads() == 1 {
        (gather(0), (gather(1), gather(2)))
    } else {
        rayon::join(|| gather(0), || rayon::join(|| gather(1), || gather(2)))
    };
    let [x, y, z] = [x?, y?, z?];
    let rays = [x, y, z].into_iter().enumerate().map(|(axis, changes)| {
        let previous = &stock.rays[axis];
        let area = ray_area(grid, axis);
        // Scan the changed histories in parallel, then add their counted
        // intervals in the original ray order so every sum is unchanged.
        let scanned: Vec<_> = changes
            .par_iter()
            .map(|(index, ray)| {
                // Most changed rays gain one counted interval. Keep the
                // first two inline so the common case does not allocate.
                let mut counted = totals.counted(ray, false);
                let head = [counted.next(), counted.next()];
                let tail: Vec<_> = counted.collect();
                (
                    has_live_volume(&previous[*index], area),
                    has_live_volume(ray, area),
                    head.into_iter().flatten().chain(tail),
                )
            })
            .collect();
        for ((index, _), (before, after, counted)) in changes.iter().zip(scanned) {
            remaining.live_rays -= usize::from(before);
            remaining.live_rays += usize::from(after);
            totals.add_intervals(axis, *index, counted, false);
        }
        previous.replace_sorted(changes)
    });
    let mut rays = rays.into_iter();
    Ok((
        std::array::from_fn(|_| rays.next().expect("three ray grids")),
        remaining,
    ))
}

pub(super) fn changed_rays(
    grid: Grid,
    axis: usize,
    previous: &ReplayVec<Ray>,
    sweeps: &[RecordedSweep],
    offset: u32,
    reused: &[bool],
) -> Result<Vec<(usize, Ray)>, String> {
    let tiles = sweep_tiles(
        grid,
        axis,
        Range::new(grid.min[axis], grid.max[axis]),
        InitialStock::Continued(previous),
        sweeps,
        offset,
        None,
        &NEVER_CANCELED,
        SweepBins::Sparse { reused },
        None,
    )?;
    let mut changes = tiles
        .into_iter()
        .flat_map(|tile| {
            let TileRays::Changed(changes) = tile.rays else {
                unreachable!("sparse sweep")
            };
            changes
        })
        .collect::<Vec<_>>();
    changes.sort_unstable_by_key(|(index, _)| *index);
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepared_deltas_match_dense_intervals_and_collision_order() {
        let shape = StockShape::Box {
            min: [-4.0; 3],
            max: [4.0; 3],
        };
        let settings = Settings {
            spacing: Some(0.25),
            ..Settings::default()
        };
        let slabs = BTreeMap::from([(
            1,
            vec![
                ProfileSlab {
                    z: [0.0, 2.0],
                    radius: SlabRadius::Linear {
                        low: 0.75,
                        high: 0.75,
                    },
                    component: Component::Cutter,
                },
                ProfileSlab {
                    z: [2.0, 3.0],
                    radius: SlabRadius::Linear {
                        low: 1.0,
                        high: 1.0,
                    },
                    component: Component::Holder,
                },
            ],
        )]);
        let start = || sweep(&[], shape, &slabs, settings, None).unwrap().stock;
        let mut dense = start();
        let mut sparse = start();
        let cuts = [
            ([-4.5, -1.0, 2.0], [4.5, 1.0, 2.0], false),
            ([-4.5, -1.0, 2.0], [4.5, 1.0, 2.0], false),
            ([0.0, 0.0, 4.5], [0.0, 0.0, -2.0], true),
            ([0.0, 0.0, -2.0], [1.0, 0.0, -2.0], false),
            ([0.0, 0.0, 6.0], [1.0, 0.0, 6.0], true),
        ];
        let mut collisions = 0;
        for (i, (from, to, rapid)) in cuts.into_iter().enumerate() {
            let pose = |tip| Pose {
                tip,
                axis: [0.0, 0.0, 1.0],
            };
            let motion = [PoseMove {
                from: pose(from),
                to: pose(to),
                rapid,
                tool: Some(1),
                op: Some(i),
                line: i,
                t0: i as f64,
                t1: (i + 1) as f64,
            }];
            let full =
                sweep_with_cutting_inset(&motion, shape, &slabs, settings, Some(&dense), Some(0.0))
                    .unwrap();
            let delta = sweep_prepared_with_cutting_inset(
                &motion,
                shape,
                &slabs,
                settings,
                &sparse,
                Some(0.0),
            )
            .unwrap();
            assert_eq!(full.removed_mm3.to_bits(), delta.removed_mm3.to_bits());
            assert_eq!(
                format!("{:?}", full.collisions),
                format!("{:?}", delta.collisions)
            );
            collisions += full.collisions.len();
            for (full, delta) in full.stock.stock.rays.iter().zip(&delta.stock.stock.rays) {
                assert!(full.iter().eq(delta.iter()));
            }
            assert_eq!(
                full.stock.remaining_mm3().to_bits(),
                delta.stock.remaining_mm3().to_bits()
            );
            assert_eq!(full.stock.is_empty(), delta.stock.is_empty());
            dense = full.stock;
            sparse = delta.stock;
        }
        assert!(collisions > 0);
    }
}
