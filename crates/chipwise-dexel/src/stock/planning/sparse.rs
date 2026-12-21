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

fn remaining(predecessor: &PlanningStock) -> Remaining {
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
    Remaining {
        live_rays,
        volume: OnceLock::new(),
    }
}

/// Count what the changed rays of one axis removed and leave live, in the
/// original ray order so every sum is the same however they were found.
fn account(
    totals: &mut ReplayTotals<'_>,
    remaining: &mut Remaining,
    axis: usize,
    previous: &ReplayVec<Ray>,
    changes: &[(usize, Ray)],
) {
    let area = ray_area(totals.grid, axis);
    // Stream directly in ray order. Only the source offset is captured
    // from totals, so each interval can be charged as it is decoded.
    for (index, ray) in changes {
        remaining.live_rays -= usize::from(has_live_volume(&previous[*index], area));
        remaining.live_rays += usize::from(has_live_volume(ray, area));
        totals.add_intervals(axis, *index, totals.counted(ray, false), false);
    }
}

pub(super) struct AuditedPrefix {
    pub covered: usize,
    rays: [ReplayVec<Ray>; 3],
}

/// A batch-local optimization can elide retraces that were submitted in
/// separate audit batches. Match every requested sweep in order, including
/// its motion, layer and exact geometry. Every unmatched audit sweep must
/// have been a no-op. A ray archives the first removal of each interval
/// permanently, so even a later cut over the same area cannot hide a change.
pub(super) fn audited_prefix(
    previous: &PlanningStock,
    audited: &PlanningStock,
    requested: &[RecordedSweep],
) -> Option<AuditedPrefix> {
    let offset = previous.stock.sweeps.len();
    let count = audited.stock.sweeps.len().checked_sub(offset)?;
    let covered = requested.len();
    let matches = |a: &RecordedSweep, b: &RecordedSweep| {
        a.same(&RecordedSweep {
            motion: previous.stock.moves.len() + b.motion,
            ..*b
        })
    };
    let history = |i| &audited.stock.sweeps[offset + i];
    if count == covered {
        return requested
            .iter()
            .enumerate()
            .all(|(i, b)| matches(history(i), b))
            .then(|| AuditedPrefix {
                covered,
                rays: audited.stock.rays.clone(),
            });
    }
    // The audit's larger stream must itself fit the same solver budgets.
    if count < covered
        || !super::super::solved_alike_in_runs(previous.stock.grid, (0..count).map(history))
    {
        return None;
    }
    let mut next = 0;
    let mut sources = Vec::with_capacity(count);
    for a in (0..count).map(history) {
        sources.push(if requested.get(next).is_some_and(|b| matches(a, b)) {
            let source = (offset + next) as u32;
            next += 1;
            Some(source)
        } else {
            None
        });
    }
    if next != covered {
        return None;
    }
    let first = offset + sources.iter().position(Option::is_none)?;
    let rebind = |axis: usize| {
        let rays = &audited.stock.rays[axis];
        let mut updates = Vec::new();
        let mut valid = true;
        rays.visit_changed(
            &previous.stock.rays[axis],
            |a, b| Arc::ptr_eq(&a.0, &b.0),
            |index, _, ray| {
                if !valid
                    || ray
                        .intervals
                        .filtered(|s| s != UNCUT && s as usize >= first)
                        .next()
                        .is_none()
                {
                    return;
                }
                let map = |s: u32| {
                    if (s as usize) < first {
                        Some(s)
                    } else {
                        sources.get(s as usize - offset).copied().flatten()
                    }
                };
                if ray
                    .intervals
                    .filtered(|s| s != UNCUT && map(s).is_none())
                    .next()
                    .is_some()
                {
                    valid = false;
                    return;
                }
                let intervals = ray
                    .intervals
                    .map_sources(|s| map(s).expect("checked the immutable archive"));
                updates.push((index, Ray::new(intervals, ray.material, ray.live_check)));
            },
        );
        valid.then(|| rays.replace_sorted(updates))
    };
    Some(AuditedPrefix {
        covered,
        rays: [rebind(0)?, rebind(1)?, rebind(2)?],
    })
}

/// Sweep any suffix on the proven rays. Account against the incoming stock
/// in the continuation's own order, with its own timing and collision tags.
pub(super) fn adopt_rays(
    predecessor: &PlanningStock,
    prefix: AuditedPrefix,
    totals: &mut ReplayTotals<'_>,
) -> Result<([ReplayVec<Ray>; 3], Remaining), String> {
    let covered = prefix.covered;
    let grid = predecessor.stock.grid;
    let sweeps: &[RecordedSweep] = totals.sweeps;
    let rest = &sweeps[covered..];
    let offset = totals.offset + covered as u32;
    let cut = |axis: usize| -> Result<ReplayVec<Ray>, String> {
        let rays = &prefix.rays[axis];
        Ok(if rest.is_empty() {
            rays.clone()
        } else {
            rays.replace_sorted(changed_rays(grid, axis, rays, rest, offset, &[])?)
        })
    };
    let (x, (y, z)) = rayon::join(|| cut(0), || rayon::join(|| cut(1), || cut(2)));
    let rays = [x?, y?, z?];
    let mut remaining = remaining(predecessor);
    for (axis, (previous, rays)) in predecessor.stock.rays.iter().zip(&rays).enumerate() {
        let mut changes = Vec::new();
        rays.visit_changed(
            previous,
            |a, b| Arc::ptr_eq(&a.0, &b.0),
            |index, _, after| changes.push((index, after.clone())),
        );
        account(totals, &mut remaining, axis, previous, &changes);
    }
    Ok((rays, remaining))
}

pub(super) fn continue_rays(
    predecessor: &PlanningStock,
    totals: &mut ReplayTotals<'_>,
    tiles: Option<&CutTiles>,
) -> Result<([ReplayVec<Ray>; 3], Remaining), String> {
    let stock = &predecessor.stock;
    let grid = stock.grid;
    let mut remaining = remaining(predecessor);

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
        account(totals, &mut remaining, axis, previous, &changes);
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
    fn transverse_row_exhaustion_keeps_the_direct_cut() {
        // 2000 radial rows per pass. These level passes just graze the
        // blank's side and spend the real cache budget on X alone.
        let shape = StockShape::Box {
            min: [0., -0.5, 0.],
            max: [24., 1999.5, 17.],
        };
        let settings = Settings {
            spacing: Some(1.),
            ..Settings::default()
        };
        let cylinder = |r, top| {
            vec![ProfileSlab {
                z: [0., top],
                radius: SlabRadius::Linear { low: r, high: r },
                component: Component::Cutter,
            }]
        };
        let slabs = BTreeMap::from([
            (1, cylinder(1., 17.)),
            (2, cylinder(2f64.next_down(), 8.)),
            (3, cylinder(10., 17.)),
        ]);
        let movement = |from, to, tool, i: usize| {
            let pose = |tip| Pose {
                tip,
                axis: [0., 0., 1.],
            };
            PoseMove {
                from: pose(from),
                to: pose(to),
                tool: Some(tool),
                rapid: false,
                op: Some(i),
                line: i + 1,
                t0: i as f64,
                t1: (i + 1) as f64,
            }
        };
        let initial = sweep(
            &[movement([0.; 3], [0.; 3], 2, 0)],
            shape,
            &slabs,
            settings,
            None,
        )
        .unwrap()
        .stock;
        let passes = MAX_CACHED_ROWS / 2000;
        let mut moves: Vec<_> = (0..passes)
            .map(|i| {
                movement(
                    [-1., -1. - i as f64 / 2000., 0.],
                    [-1., 2001., 0.],
                    1,
                    i + 1,
                )
            })
            .collect();
        // At y=0 this cut starts at 2, one ulp inside the live ray.
        // On recentering, its lower limit and the root both become -8.
        let tip = [10., 6., 0.];
        moves.push(movement(tip, tip, 3, passes + 1));
        let run = |base: &PlanningStock, moves: &[PoseMove]| {
            sweep_prepared_with_cutting_inset(moves, shape, &slabs, settings, base, None)
                .unwrap()
                .stock
        };
        // One fewer graze lets the commit adopt every cached row.
        let below = run(&initial, &moves[..passes - 1]);
        let short = run(&below, &moves[passes..]);
        let mut fewer = moves.clone();
        fewer.remove(passes - 1);
        let accepted = sweep_prepared_from(
            &fewer, shape, &slabs, settings, &initial, None, None, &short,
        )
        .unwrap();
        assert_eq!(accepted.adopted, passes);

        let full = run(&below, &moves[passes - 1..passes]);
        let split = run(&full, &moves[passes..]);
        let fresh = run(&initial, &moves);
        let committed = sweep_prepared_from(
            &moves, shape, &slabs, settings, &initial, None, None, &split,
        )
        .unwrap();
        let edge = |stock: &PlanningStock| stock.stock.rays[0][0].material.unwrap().low;
        // Below z=8 the unsplit solve restores the exact lower limit.
        // Both remove the same interval after snapping, but only the
        // direct solve refreshes the envelope. Reusing it on a higher ray
        // with different limits would shift that ray's first cut by one ulp.
        assert_eq!(edge(&split), 2f64.next_down());
        assert_eq!(edge(&fresh), 18.);
        assert_eq!(
            split.stock.rays[0][0].intervals,
            fresh.stock.rays[0][0].intervals
        );
        assert_eq!(committed.adopted, 0);
        let high = &committed.stock.stock.rays[0][8 * 2000];
        let removed = high.intervals.filtered(|s| s != UNCUT).next().unwrap();
        assert_eq!(removed.range.low, 2.);
        assert_eq!(removed.source as usize, passes + 1);
        for (a, b) in committed.stock.stock.rays.iter().zip(&fresh.stock.rays) {
            assert!(a.iter().eq(b.iter()));
        }
    }

    /// A continuation takes an audited stock's rays only when that stock is
    /// its predecessor cut by exactly its sweeps, or its first moves'
    /// sweeps, in order; it sweeps the rest on them. It then equals the
    /// swept continuation in every ray, total, collision, fingerprint and
    /// historical query, however the audit grouped and timed the moves. A
    /// gap, a reordering, an extra removal, another
    /// predecessor, another blank, another tool or an extra move is swept
    /// instead, with the same result.
    #[test]
    fn audited_rays_are_taken_only_for_the_same_cuts_of_the_same_stock() {
        let shape = StockShape::Box {
            min: [-4.0; 3],
            max: [4.0; 3],
        };
        let settings = Settings {
            spacing: Some(0.25),
            ..Settings::default()
        };
        let tool = |cutter: f64| {
            BTreeMap::from([(
                1,
                vec![
                    ProfileSlab {
                        z: [0.0, 2.0],
                        radius: SlabRadius::Linear {
                            low: cutter,
                            high: cutter,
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
            )])
        };
        let slabs = tool(0.75);
        let start = || sweep(&[], shape, &slabs, settings, None).unwrap().stock;
        let (sin, cos) = chipwise_trig::sin_cos(0.3);
        // Slots, a pass repeated, a rapid into stock, a tilting cut.
        let cuts = [
            ([-4.5, -1.0, 2.0], [4.5, -1.0, 2.0], [0.0, 0.0, 1.0], false),
            ([-4.5, -1.0, 2.0], [4.5, -1.0, 2.0], [0.0, 0.0, 1.0], false),
            ([2.0, -4.5, 1.0], [2.0, 4.5, 1.0], [0.0, 0.0, 1.0], false),
            ([0.0, 0.0, 4.5], [0.0, 0.0, -2.0], [0.0, 0.0, 1.0], true),
            ([-3.0, 2.0, 0.5], [-1.0, 2.0, 0.5], [sin, 0.0, cos], false),
            ([0.0, 0.0, 6.0], [1.0, 0.0, 6.0], [0.0, 0.0, 1.0], true),
            // Only in an audit that cut more than the commit.
            ([-4.5, 1.5, 1.5], [4.5, 1.5, 1.5], [0.0, 0.0, 1.0], false),
        ];
        // The moves `order` names, timed from `t0` and tagged `op`.
        let timed = |order: &[usize], t0: f64, op: usize| -> Vec<PoseMove> {
            order
                .iter()
                .enumerate()
                .map(|(i, &cut)| {
                    let (from, to, axis, rapid) = cuts[cut];
                    let t = t0 + 2.0 * i as f64;
                    PoseMove {
                        from: Pose {
                            tip: from,
                            axis: [0.0, 0.0, 1.0],
                        },
                        to: Pose { tip: to, axis },
                        rapid,
                        tool: Some(1),
                        op: Some(op),
                        line: i + 1,
                        t0: t,
                        t1: t + 1.5,
                    }
                })
                .collect()
        };
        let all: Vec<usize> = (0..6).collect();
        // `moves` committed to `base` in runs of the given lengths.
        let audit = |base: &PlanningStock,
                     moves: &[PoseMove],
                     runs: &[usize],
                     slabs: &BTreeMap<u32, Vec<ProfileSlab>>| {
            let mut stock = None::<PlanningStock>;
            let mut rest = moves;
            for &run in runs {
                let (head, tail) = rest.split_at(run);
                let previous = stock.as_ref().unwrap_or(base);
                let next =
                    sweep_prepared_with_cutting_inset(head, shape, slabs, settings, previous, None)
                        .unwrap();
                stock = Some(next.stock);
                rest = tail;
            }
            stock.unwrap()
        };
        let base = start();
        let moves = timed(&all, 100.0, 7);
        let fresh =
            sweep_prepared_with_cutting_inset(&moves, shape, &slabs, settings, &base, Some(0.0))
                .unwrap();
        assert!(fresh.adopted == 0 && !fresh.collisions.is_empty() && fresh.removed_mm3 > 0.0);
        let sweeps = fresh.stock.stock.sweeps.len();
        let commit = |audited: &PlanningStock| {
            sweep_prepared_from(
                &moves,
                shape,
                &slabs,
                settings,
                &base,
                Some(0.0),
                None,
                audited,
            )
            .unwrap()
        };
        let points = [
            [0.0, -1.0, 1.9],
            [2.0, 0.0, 0.8],
            [0.0, 0.0, 0.0],
            [-2.0, 2.0, 0.4],
        ];
        let same = |taken: &PlanningSweep, label: &str| {
            let (a, b) = (&taken.stock, &fresh.stock);
            for (axis, (a, b)) in a.stock.rays.iter().zip(&b.stock.rays).enumerate() {
                assert!(a.iter().eq(b.iter()), "{label}: axis {axis} rays");
            }
            assert_eq!(
                taken.removed_mm3.to_bits(),
                fresh.removed_mm3.to_bits(),
                "{label}"
            );
            assert_eq!(
                format!("{:?}", taken.collisions),
                format!("{:?}", fresh.collisions),
                "{label}"
            );
            assert_eq!(
                a.remaining_mm3().to_bits(),
                b.remaining_mm3().to_bits(),
                "{label}"
            );
            assert_eq!(a.is_empty(), b.is_empty(), "{label}");
            assert_eq!(
                a.material_fingerprint(),
                b.material_fingerprint(),
                "{label}"
            );
            assert_eq!(a.cutting_fingerprint(), b.cutting_fingerprint(), "{label}");
            for time in [100.5, 101.0, 103.0, 107.0, 111.0, f64::INFINITY] {
                for point in points {
                    assert_eq!(a.contains(point, time), b.contains(point, time), "{label}");
                }
            }
        };

        // The audit's own timing, tags and grouping.
        let audited = timed(&all, 0.0, 1);
        for runs in [&[6][..], &[2, 4], &[2, 1, 3], &[2, 1, 1, 1, 1]] {
            let taken = commit(&audit(&base, &audited, runs, &slabs));
            assert_eq!(taken.adopted, sweeps, "runs {runs:?}");
            same(&taken, &format!("runs {runs:?}"));
        }
        // An audit of the first moves; the rest are swept on its rays.
        for (moves, runs) in [(1, &[1][..]), (3, &[3]), (4, &[2, 2])] {
            let taken = commit(&audit(&base, &audited[..moves], runs, &slabs));
            assert!(taken.adopted > 0 && taken.adopted < sweeps, "{moves} moves");
            same(&taken, &format!("{moves} moves"));
        }

        // The path compiler drops horizontal retraces within one submission.
        // Across audit batches they remain, shifting every later source index.
        // A reverse traversal and a change of tag still have the same rays
        // if that discarded sweep removed nothing.
        let mut reversed = audited.clone();
        let motion = &mut reversed[1];
        std::mem::swap(&mut motion.from, &mut motion.to);
        motion.rapid = true;
        for (label, path) in [("separate", &audited), ("reversed", &reversed)] {
            let split = audit(&base, path, &[1, 5], &slabs);
            assert!(split.stock.sweeps.len() > sweeps);
            let taken = commit(&split);
            assert_eq!(taken.adopted, sweeps, "{label}");
            same(&taken, label);
            // Remapped sources must also survive a new suffix swept on top.
            let partial = commit(&audit(&base, &path[..3], &[1, 2], &slabs));
            assert!(partial.adopted > 0 && partial.adopted < sweeps, "{label}");
            same(&partial, label);
        }

        let sibling = audit(&base, &timed(&[2], 0.0, 1), &[1], &slabs);
        let gap = timed(&[0, 1, 3, 4, 5], 0.0, 1);
        let order = timed(&[0, 2, 1, 3, 4, 5], 0.0, 1);
        let extra = timed(&[0, 1, 2, 3, 4, 5, 6], 0.0, 1);
        let refused = [
            // Matching the other moves is insufficient. The unmatched move
            // removed material and owns intervals, even if later cuts cross it.
            (
                "extra removal",
                audit(&base, &timed(&[0, 6, 2, 3, 4, 5], 0.0, 1), &[1, 5], &slabs),
            ),
            ("gap", audit(&base, &gap, &[2, 3], &slabs)),
            ("order", audit(&base, &order, &[6], &slabs)),
            (
                "sibling",
                audit(&sibling, &timed(&all, 10.0, 1), &[6], &slabs),
            ),
            ("blank", audit(&start(), &audited, &[6], &slabs)),
            ("tool", audit(&base, &audited, &[6], &tool(0.8))),
            ("extra", audit(&base, &extra, &[7], &slabs)),
            ("uncut", audit(&base, &[], &[0], &slabs)),
        ];
        for (label, audited) in &refused {
            let swept = commit(audited);
            assert_eq!(swept.adopted, 0, "{label}");
            same(&swept, label);
        }
    }

    #[test]
    fn wide_clear_empties_fragmented_rays_on_two_axes() {
        for axis in [0, 2] {
            fragmented_clear(axis, 8);
        }
    }

    fn fragmented_clear(axis: usize, side: usize) {
        let length = side as f64;
        let shape = StockShape::Box {
            min: [0.; 3],
            max: [length; 3],
        };
        let settings = Settings {
            spacing: Some(0.25),
            ..Settings::default()
        };
        let slab = |height| {
            vec![ProfileSlab {
                z: [0., height],
                radius: SlabRadius::Linear {
                    low: length,
                    high: length,
                },
                component: Component::Cutter,
            }]
        };
        let slabs = BTreeMap::from([(1, slab(0.5)), (2, slab(length))]);
        let pass = |line: usize, depth: f64, tool| {
            let mut tip = [length * 0.5; 3];
            tip[axis] = depth;
            let mut direction = [0.; 3];
            direction[axis] = 1.;
            let from = Pose {
                tip,
                axis: direction,
            };
            tip[(axis + 1) % 3] += 0.25;
            PoseMove {
                from,
                to: Pose {
                    tip,
                    axis: direction,
                },
                rapid: false,
                tool: Some(tool),
                op: Some(line),
                line,
                t0: line as f64,
                t1: (line + 1) as f64,
            }
        };
        // Remove the first half of every millimetre. Every axial ray
        // retains one live interval per band. Half the transverse rays
        // in each of the other two grids remain completely uncut.
        let bands: Vec<_> = (0..side).map(|i| pass(i, i as f64, 1)).collect();
        let prior = sweep(&bands, shape, &slabs, settings, None).unwrap().stock;
        let area = (side * 4).pow(2);
        assert_eq!(remaining(&prior).live_rays, 2 * area);
        assert!(
            prior.stock.rays[axis].iter().all(|ray| ray
                .intervals
                .filtered(|source| source == UNCUT)
                .count()
                == side)
        );
        let clear = [pass(side, 0., 2)];
        let full = sweep(&clear, shape, &slabs, settings, Some(&prior)).unwrap();
        let delta =
            sweep_prepared_with_cutting_inset(&clear, shape, &slabs, settings, &prior, Some(0.))
                .unwrap();
        assert!((full.removed_mm3 - length.powi(3) / 2.).abs() < 1e-8 * length.powi(3));
        assert_eq!(full.removed_mm3.to_bits(), delta.removed_mm3.to_bits());
        assert!(full.collisions.is_empty() && delta.collisions.is_empty());
        assert_eq!(delta.stock.sparse_remaining.as_ref().unwrap().live_rays, 0);
        assert!(delta.stock.is_empty() && full.stock.is_empty());
        assert_eq!(delta.stock.remaining_mm3(), 0.);
        for (a, b) in full.stock.stock.rays.iter().zip(&delta.stock.stock.rays) {
            assert!(a.iter().eq(b.iter()));
        }
    }

    #[test]
    fn prepared_deltas_match_dense_intervals_and_collision_order() {
        check_deltas([4.0; 3], 0.75, false);
        // Two broad slabs change runs of neighboring rays across tile
        // rows, with partial tiles at the grid edges.
        check_deltas([4.75, 4.25, 4.5], 6.0, true);
    }

    fn check_deltas(max: [f64; 3], radius: f64, full_width: bool) {
        let shape = StockShape::Box {
            min: [-4.0; 3],
            max,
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
                        low: radius,
                        high: radius,
                    },
                    component: Component::Cutter,
                },
                ProfileSlab {
                    z: [2.0, 3.0],
                    radius: SlabRadius::Linear {
                        low: radius + 0.25,
                        high: radius + 0.25,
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
        let passes = cuts.into_iter().enumerate().map(|(i, (from, to, rapid))| {
            let pose = |tip| Pose {
                tip,
                axis: [0.0, 0.0, 1.0],
            };
            vec![PoseMove {
                from: pose(from),
                to: pose(to),
                rapid,
                tool: Some(1),
                op: Some(i),
                line: i,
                t0: i as f64,
                t1: (i + 1) as f64,
            }]
        });
        // Four separated passes in a single continuation exercise several
        // newly removed intervals per ray on a previously cut grid.
        let batch = || {
            [-3., -1., 1., 3.]
                .into_iter()
                .enumerate()
                .map(|(j, x)| {
                    let pose = |y| Pose {
                        tip: [x, y, -3.75],
                        axis: [0., 0., 1.],
                    };
                    let i = cuts.len() + j;
                    PoseMove {
                        from: pose(-4.5),
                        to: pose(4.5),
                        rapid: false,
                        tool: Some(1),
                        op: Some(cuts.len()),
                        line: i,
                        t0: i as f64,
                        t1: (i + 1) as f64,
                    }
                })
                .collect()
        };
        for (i, motion) in passes.chain((!full_width).then(batch)).enumerate() {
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
            if motion.len() > 1 {
                let offset = sparse.stock.sweeps.len() as u32;
                assert!(delta.stock.stock.rays[0].iter().any(|ray| {
                    ray.intervals
                        .filtered(|source| (offset..UNCUT).contains(&source))
                        .count()
                        >= motion.len()
                }));
            }
            if full_width && i == 0 {
                let stock = &delta.stock.stock;
                let z = &stock.rays[2];
                let width = stock.grid.dims[0];
                assert!(width > TILE && !width.is_multiple_of(TILE));
                assert_ne!(z[0], sparse.stock.rays[2][0]);
                assert!(Arc::ptr_eq(&z[TILE - 1].0, &z[width].0));
                assert!(Arc::ptr_eq(&z[width - 1].0, &z[2 * width - 1].0));
            }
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
