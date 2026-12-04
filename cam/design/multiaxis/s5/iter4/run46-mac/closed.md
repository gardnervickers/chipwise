# S5 run 46 · Plan time by algorithm

## Stock-query amplification and trial cost

Scratch-only counters on `06d54ba0` replayed the Run 45 isolated targets with their frozen incoming stock. Off and link choice each use their corresponding Run 45 incoming prefix. The denominator is the number of raster bits actually changed from live to cleared across all disc stamps, including speculative stamps and those subsequently rolled back. A stamp's numerator is the number of cell positions represented by its row spans, although the stamp visits them as bit masks. For queries, the numerator counts live backing cells yielded before the analytic recent-sweep filter. The wedge column isolates the query in `wedge::measure`. All eight instrumented outputs match the saved non-clock hashes.

Each trial column is **built / kept / discarded CPU s**. CPU is measured on the planner thread in trial setup and chord certification, attributed to the original call site. The sites are `closed::certify_span`, `passes::certify_prefix` and the continue branch of `wedge::certify_chain`. Clone alternatives are included at their original call site, with only the work done on the clone charged to it. Geometry and arrival work outside these trial operations is covered by the whole-schedule profiles below.

| Level | Link choice | Cells changed | Full residue × | Other local residue × | Wedge residue × | Stamp × | Closed span | Pass prefix | Wedge continue | Stock copied, GB |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Bracket L2 | link | 1,176,020 | 30.511 | 0 | 0.353 | 1,761.987 | 1,182 / 11 / 0.035 | 2,087 / 24 / 0.160 | 7 / 0 / 0.000 | 0.312 |
| Bracket L2 | off | 1,176,020 | 30.511 | 0 | 0.353 | 1,761.987 | 1,182 / 11 / 0.035 | 2,087 / 24 / 0.160 | 7 / 0 / 0.000 | 0.312 |
| Manifold L2 | link | 4,554,259 | 119.557 | 0.032 | 42.755 | 1,934.562 | 22,249 / 272 / 0.707 | 4,603 / 16 / 0.460 | 0 / 0 / 0.000 | 3.976 |
| Manifold L2 | off | 4,554,259 | 119.557 | 0.032 | 42.755 | 1,934.562 | 22,249 / 272 / 0.714 | 4,603 / 16 / 0.460 | 0 / 0 / 0.000 | 3.976 |
| Manifold L3 | link | 4,796,959 | 139.184 | 0.044 | 38.820 | 3,977.993 | 20,906 / 269 / 0.728 | 5,331 / 14 / 1.078 | 0 / 0 / 0.000 | 4.832 |
| Manifold L3 | off | 4,796,959 | 139.184 | 0.044 | 38.820 | 3,977.993 | 20,906 / 269 / 0.735 | 5,331 / 14 / 1.073 | 0 / 0 / 0.000 | 4.832 |
| Mold L11 | link | 17,269,548 | 13.403 | 0.000 | 0.005 | 3,157.098 | 1,203 / 15 / 0.254 | 37,872 / 237 / 9.855 | 0 / 0 / 0.000 | 7.214 |
| Mold L11 | off | 17,269,548 | 13.403 | 0.000 | 0.005 | 3,157.098 | 1,203 / 15 / 0.256 | 37,872 / 237 / 9.876 | 0 / 0 / 0.000 | 7.214 |

**Disc stamping was the largest multiplier.** Manifold L3 represented 19.08 billion cell positions across 1.48 million rasterised discs for 4.80 million bit changes, or 3,978×. Mold L11 represented 54.52 billion positions and copied 7.21 GB of backing bitmap across 34,032 copy-on-write forks. Its pass-prefix call spent about 9.9 CPU seconds in discarded trial setup and certification. Manifold's whole-residue walks were the next largest enumeration multiplier. [Scratch trial and stock counters](/private/tmp/s5-run46/results/probe)

## Algorithm change

The backing raster is split into copy-on-write bands of 16 rows. A trial shares the backing bands when forked. Its first write copies the band-pointer array and then only the bands it writes. Discarding it drops the share. A per-band count of nonempty row words lets stamping skip empty regions of the disc's horizontal bounding interval. A row-level mask skips empty rows in occupied bands. The original half-span `sqrt(max(R² − dy², 0))` is bounded by `sqrt(R²)`, so a skipped row has no live bit the old span could clear. Retained rows still use the original radius, inverse lattice rounding and mask. A journal rollback restores the word, the per-band occupancy and the backing population together.

A cached full-residue count uses the backing population and subtracts backing cells covered by the active analytic discs. Its conservative axis bounds use the same squared comparisons as the disc predicate. The remaining cells run through the original analytic predicate. Counts invalidate with stamps and are restored with a rejected sweep. Partial iterators and callers consuming points or component cells still walk the original order. The change touches neither trial ranking nor which alternatives are certified.

The focused tests compare the indexed stamp against the original unindexed row loop, and compare the cached count against enumeration through shared forks, tangent cells and rejected sweeps.

## Whole-schedule CPU

Time is user plus system CPU for one whole schedule with the frozen sections and the same posted-stock model. The three schedules ran in each configuration, serially at `nice -n 15` with one Rayon thread. The profiler sampled the same process every 19 ms. Operation CPU is estimated by assigning exclusive samples to the closest identifiable operation on the stack, then scaling by process CPU. Inlined work can be charged to the parent. The totals are process receipts. These runs include schedule preparation, evaluation and export.

| Sample | Mode | Before CPU s | After CPU s | CPU saved |
|---|---|---:|---:|---:|
| Bracket | off | 50.850 | 48.371 | +4.9% |
| Bracket | link | 50.713 | 48.352 | +4.7% |
| Mold | off | 74.248 | 67.972 | +8.5% |
| Mold | link | 81.828 | 75.528 | +7.7% |
| Manifold | off | 89.445 | 75.272 | +15.8% |
| Manifold | link | 103.185 | 89.009 | +13.7% |

| Operation, CPU s before → after | Bracket off | Bracket link | Mold off | Mold link | Manifold off | Manifold link |
|---|---:|---:|---:|---:|---:|---:|
| Disc stamps / bitmap writes | 1.47 → 0.86 | 1.37 → 1.01 | 6.42 → 3.05 | 6.66 → 3.57 | 4.69 → 2.65 | 4.41 → 3.11 |
| Residue queries | 2.44 → 0.84 | 2.50 → 0.78 | 4.92 → 0.80 | 4.77 → 0.65 | 5.03 → 0.25 | 4.92 → 0.13 |
| Wedge residue geometry | 0.11 → 0.19 | 0.04 → 0.02 | 0.00 → 0.00 | 0.00 → 0.00 | 17.81 → 17.52 | 17.09 → 17.06 |
| Capsule geometry | 0.00 → 0.02 | 0.04 → 0.04 | 0.00 → 0.00 | 0.00 → 0.00 | 10.68 → 10.03 | 9.73 → 11.07 |
| Legal / protected geometry | 1.54 → 1.27 | 1.54 → 1.20 | 9.68 → 10.55 | 9.98 → 10.11 | 7.57 → 7.89 | 7.82 → 7.47 |
| Trial chord certificates | 1.94 → 1.67 | 1.62 → 1.96 | 10.92 → 12.17 | 11.16 → 12.89 | 6.03 → 6.90 | 6.14 → 6.71 |
| Local stock clearance | 3.03 → 3.02 | 3.28 → 2.89 | 16.22 → 15.54 | 15.83 → 14.27 | 4.27 → 4.37 | 4.43 → 3.56 |
| Scheduled arrivals | 36.31 → 36.06 | 35.20 → 35.31 | 12.56 → 12.45 | 12.19 → 12.47 | 10.58 → 11.06 | 11.92 → 12.10 |
| Routing / transfers | 0.32 → 0.32 | 1.03 → 0.80 | 0.46 → 0.50 | 7.17 → 7.19 | 0.23 → 0.29 | 13.26 → 12.85 |
| Field / chart | 0.25 → 0.65 | 0.53 → 0.59 | 1.56 → 1.75 | 1.47 → 1.85 | 1.45 → 1.68 | 1.47 → 1.47 |
| Other front and wall planning | 1.75 → 1.86 | 1.60 → 1.92 | 8.69 → 8.58 | 9.27 → 9.02 | 19.66 → 11.13 | 19.86 → 11.36 |
| Schedule I/O / evaluator | 1.70 → 1.62 | 1.96 → 1.81 | 2.82 → 2.59 | 3.32 → 3.51 | 1.45 → 1.49 | 2.14 → 2.12 |

The largest remaining named Manifold operation is the local wedge residue walk, at 17.52 s off and 17.06 s with link choice. Bracket still spends about 35–36 s in scheduled arrivals. Mold still spends about 14–16 s in local stock clearance.

### Top ten after, exclusive sampled CPU share

**Bracket** · 2,294 off stacks · 2,292 link stacks

| Rank | Default | Share | Link choice | Share |
|---:|---|---:|---|---:|
| 1 | `quicksort<usize>` | 29.3% | `quicksort<usize>` | 27.7% |
| 2 | `s5::clearance::axial_geometry::covers` | 8.9% | `s5::clearance::axial_geometry::covers` | 8.7% |
| 3 | `small_sort_network<usize>` | 6.4% | `small_sort_network<usize>` | 7.2% |
| 4 | `quicksort<f64>` | 5.0% | `quicksort<f64>` | 5.5% |
| 5 | `madvise` | 3.9% | `<s5::plan::material::Material>::occupied` | 3.8% |
| 6 | `clear_capsule row predicate` | 3.1% | `Vec::dedup_by` | 3.2% |
| 7 | `<s5::plan::material::Material>::occupied` | 3.0% | `small_sort_network<f64>` | 2.9% |
| 8 | `Vec::dedup_by` | 2.8% | `clear_capsule row predicate` | 2.7% |
| 9 | `small_sort_network<f64>` | 2.8% | `ClearedColumns::classify_axial_access` | 2.5% |
| 10 | `ClearedColumns::classify_axial_access` | 2.6% | `madvise` | 2.4% |

**Mold** · 3,233 off stacks · 3,593 link stacks

| Rank | Default | Share | Link choice | Share |
|---:|---|---:|---|---:|
| 1 | `<s5::plan::material::Material>::occupied` | 16.4% | `<s5::plan::material::Material>::occupied` | 15.1% |
| 2 | `clear_capsule row predicate` | 11.8% | `protected edge predicate` | 9.8% |
| 3 | `protected edge predicate` | 11.4% | `clear_capsule row predicate` | 9.4% |
| 4 | `clear_capsule row walk` | 8.1% | `clear_capsule row walk` | 6.7% |
| 5 | `quicksort<usize>` | 6.4% | `quicksort<usize>` | 5.4% |
| 6 | `<s5::plan::field::Polygon>::contains` | 4.5% | `<s5::plan::material::Material>::stamp_with` | 4.4% |
| 7 | `<s5::plan::material::Material>::stamp_with` | 4.0% | `<s5::plan::field::Polygon>::contains` | 4.3% |
| 8 | `<s5::plan::field::Field>::clears_protected_chord` | 3.1% | `core::num::imp::flt2dec::strategy::dragon::format_exact` | 3.7% |
| 9 | `<s5::plan::field::Polygon>::contains_chord_with_tolerance` | 2.6% | `<s5::plan::field::Polygon>::contains_chord_with_tolerance` | 2.5% |
| 10 | `<s5::plan::material::Material>::clear_capsule` | 2.3% | `<s5::plan::material::Material>::clear_capsule` | 2.5% |

**Manifold** · 3,579 off stacks · 4,231 link stacks

| Rank | Default | Share | Link choice | Share |
|---:|---|---:|---|---:|
| 1 | `wedge::measure residue filter` | 22.0% | `wedge::measure residue filter` | 17.8% |
| 2 | `<s5::plan::wavefront::closed::distance_test::Capsule>::contains` | 13.3% | `<s5::plan::wavefront::closed::distance_test::Capsule>::contains` | 12.4% |
| 3 | `<s5::plan::material::Material>::occupied` | 7.9% | `<s5::plan::material::Material>::occupied` | 6.5% |
| 4 | `s5::plan::field::intersection_parameters` | 6.4% | `core::num::imp::flt2dec::strategy::dragon::format_exact` | 6.2% |
| 5 | `quicksort<usize>` | 5.7% | `quicksort<usize>` | 6.1% |
| 6 | `Vec<f64>::extend_trusted` | 4.6% | `s5::plan::field::intersection_parameters` | 4.6% |
| 7 | `<s5::plan::material::Material>::stamp_with` | 3.3% | `Vec<f64>::extend_trusted` | 3.5% |
| 8 | `protected edge predicate` | 3.2% | `protected edge predicate` | 3.2% |
| 9 | `closed::next` | 2.9% | `<s5::plan::material::Material>::stamp_with` | 3.1% |
| 10 | `clear_capsule row predicate` | 2.4% | `closed::next` | 2.8% |

[Whole-schedule receipts and stack captures](/private/tmp/s5-run46/results) · [Full symbols and sample counts](/private/tmp/s5-run46/profiles.csv) · [Estimated operation CPU](/private/tmp/s5-run46/profiles.json)

## Output identity

The isolated level jobs use the Run 45 incoming-prefix harness in scratch. The whole schedules start from level zero with that harness disabled. The Run 45 non-clock SHA-256 comparison preserves the planned and posted motion, their mappings, stock and guard measures, all status flags and every other non-clock field. It strips only keys ending `_ms` and compares canonical JSON bytes.

| Run 45 configuration | Matched | Targets |
|---|---:|---|
| Wavefront off and link choice | 14/14 | Bracket L2, Manifold L2/L3/L5/L6, Mold L11/L12 |
| Tracker Auto, bridges and link choice | 7/7 | Same seven levels |
| Wavefront bites and link choice | 2/2 | Mold L11/L12 |
| Coupon off and link choice | 8/8 | d base, e mirror, f base, p mirror |

Both focused stock tests passed. The tracker parity ran from a copy of the Run 45 scratch tracker at `081f4bba`, with its own boxed residue query preserved and the stock changes overlaid. [All 31 hashes](/private/tmp/s5-run46/parity.json) · [Focused test log](/private/tmp/s5-run46/focused.log)


## Representation and the 3 s budget

All 12 Manifold frozen levels allocate 1,366 × 1,046 lattice centres, or 1,428,836 centres at R/64 = 0.09375 mm. One padded bitmap is 22 × 1,046 × 8 = 184,096 bytes. The band index adds 1,452 column counters and 528 bytes of band pointers, plus band and allocator headers. A single diameter-wide stamp touches at most nine bands, about 25 KB of bitmap payload when it actually writes across all nine. A trial can touch more bands as it advances.

At R/8 = 0.75 mm the same extent is about 171 × 131 = 22,401 centres, 63.8× fewer, with 3,144 bytes of padded bitmap before exact boundary data. Area walks could fall by up to about 64×. A one-cell-wide band around the cutter circumference falls from about 402 to 50 cells, or 8×. Exact boundary refinement would also need to visit candidate wall and swept-boundary segments and decide their actual intersections. A boundary-only index could save most interior work where boundaries are simple. Fragmentation and overlap would govern both its storage and query cost.

- Manifold off: 75.3 CPU s total. The identified stock operations account for 24.8 s. Dividing those by 64 with zero refinement overhead still gives 50.48 + 24.80/64 = **50.86 s**.
- Manifold link: 89.0 CPU s total. The identified stock operations account for 23.9 s. Dividing those by 64 with zero refinement overhead still gives 65.15 + 23.86/64 = **65.53 s**.

The 3 s budget is outside the measured scope of a raster-only optimisation. Keeping this representation would also require reducing the remaining work in front construction, trial certification and scheduled arrivals. The same work remains if the stock grid alone is replaced.

## Files and Box checks

- `cam/spikes/s5-front/src/plan/material_rows.rs` implements the indexed copy-on-write bands and the unchanged per-row stamp.
- `cam/spikes/s5-front/src/plan/material_count.rs` implements the cached residue count and the focused stock tests.
- The shared hook in `cam/spikes/s5-front/src/plan/material.rs` selects the band storage, delegates unconsumed iterator counts, reads row slices and invalidates or restores the cached state as the analytic stamp history changes. The original stamp body moved into the new stock module. There are no hooks in wavefront selection, linking or posting.
- Fixture-literal scan found no added fixture constants or identity-based control flow. Production sources were untouched.

The Box should run the full 37-level chronological parity and 64-coupon parity against `06d54ba0`, including posted coverage, the existing flag combinations and the p mirror bites-on witness. Then run the pinned production camcheck on the three samples, independent planar replay, and the full serial timing/profile matrix, including the current Tracker Auto build with bridges and link choice.
