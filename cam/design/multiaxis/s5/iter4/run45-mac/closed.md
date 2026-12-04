# S5 run 45 · Finishing allowance and planner CPU

## Mold L11 finishing allowance

**The allowance admits no whole stroke and clears 0 of 16.752 mm² on either arrival stock.** Each of the eight kernel strokes has a confirmed right-side load witness above the 56.966245° finishing cap, even if the full 1% length allowance were available. The result also holds for the six tracker starts that had certified removal-free access.

I used the Run 44 complete chord receipts, with the original frozen arrival stock and the same hypothetical stamps for earlier chords within each independent kernel stroke. A witness is a conservative lower bound on peak engagement, computed from the angular stock intervals at a fixed station. The exact peak can be higher. The per-chord ledger records each witnessed lower bound, the station that establishes it, and the 90° geometric upper bound for the right side where a tighter bound is unavailable. A focused proof at the finishing cap certified the four chords whose original witnesses fell below the cap. All four belong to strokes independently excluded by a second chord. [All 103 failing chords](/private/tmp/s5-run45/allowance-chords.tsv)

| Arrival stock | Normal-load failures, chords | Proven above 56.966245° | Strokes within allowance | Mask cleared | Above-normal length on admissible strokes | Length of all normal-failed chords |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Wavefront, 87.2012% | 35 | 32 | 0/8 | 0 mm² | 0 / 4,987.770 mm (0%) | 34.817 mm (0.698%) |
| Tracker Auto, 91.8011% | 68 | 67 | 0/8 | 0 mm² | 0 / 5,466.746 mm (0%) | 92.417 mm (1.691%) |

The last column charges a whole chord when any station exceeds normal. It is the chord-counting consequence of forcing the hypothetical strokes through the stock. No section of those refused strokes is charged to an emitted finishing budget.

| Kernel stroke | Mask, mm² | Wavefront failed chords above cap / normal failures | Wavefront peak at least | Tracker failed chords above cap / normal failures | Tracker peak at least |
| --- | ---: | ---: | ---: | ---: | ---: |
| 867–937 | 0.070 | 4/4 | 68.733° | 6/7 | 90.000° |
| 939–949 | 0.562 | 2/2 | 75.072° | 5/5 | 90.000° |
| 951–960 | 1.169 | 3/3 | 75.739° | 7/7 | 90.000° |
| 964–1018 | 2.338 | 3/3 | 76.712° | 8/8 | 90.000° |
| 1020–1029 | 3.217 | 5/5 | 79.504° | 10/10 | 90.000° |
| 1033–1089 | 2.900 | 3/4 | 80.857° | 10/10 | 90.000° |
| 1091–1102 | 3.331 | 5/6 | 84.584° | 12/12 | 90.000° |
| 1104–1112 | 3.164 | 7/8 | 88.784° | 9/9 | 90.000° |

| Chord | Arrival stock | Peak lower bound | Certified upper bound at finishing cap |
| ---: | --- | ---: | ---: |
| 931 | Tracker | 51.754524° | 56.250000° |
| 1086 | Wavefront | 56.149446° | 56.953125° |
| 1097 | Wavefront | 51.054258° | 56.250000° |
| 1105 | Wavefront | 53.268244° | 56.250000° |

## Planner changes

Closed-pocket front selection builds one X-ordered index of the live bank per visit. Each clipped contour edge looks up a conservatively padded interval and applies the original segment projection to those candidates. The fast norm comparison uses squared distances only when they are separated by a floating-point guard. Near boundaries and ordering ties, the existing hypot predicate or ordering decides. Contour and station tie order are preserved. The wall-tip residue fold precomputes suffix capsules, keeps an active shortlist per raster row, and shrinks the original centred raster query with an extra station of padding. It accumulates the surviving positions in the original row order, so the centroid sum rounds the same way. Closed leads also reuse the single immutable start-clearance test across their lead shapes.

For wall-span arrival checks after a bite, the continuous proof reuses verdicts only for the same committed sweep generation, pending sweeps in the same chronological order, bit-identical chord endpoints and bit-identical ceiling. The bounded cache can skip storing a result. It cannot refuse a chord. Refined bands use a local sweep bounds tree to discard geometrically irrelevant sweeps, retain the original indexed-bin eligibility test, and run the original leaf predicate on the remainder. The shallow proof uses the original bin walk. A definitive load refusal returns before the climb calculation, preserving the original refusal priority. This changes neither the engagement ceiling nor the proof's subdivision or finishing rules.

The stock raster and exact residual-count semantics stay in the existing shared Material implementation. This change avoids work within queries and retains the existing incremental stock stamps. A global incremental live-cell count would need a shared stock change that accounts for both stamped raster words and the recent analytic discs, including rollback. It was outside the owned-file edit scope.

## Targeted timings and identity

The Mac ran isolated levels, one planner process at a time, under `nice -n 15`, four Cargo build jobs and four test threads. The measured planners used one Rayon thread. CPU seconds are process user plus system time, including input, stock preparation, all trial planning and posting-map export. The profiler observes the same after process and its CPU is outside the measured planner process. These sums cover the selected levels, with full operations and the timing matrix deferred to the Box.

Matched inputs use frozen section dumps and Run 39c incoming paths. Within each before/after pair the model, incoming sweep prefix and prior cursor agree. Off uses the archived flags-off prefix; link choice, bites and the tracker use the archived flags-on prefix. The tracker timings therefore compare isolated configuration work on a controlled incoming stock, rather than regenerate the tracker across the preceding levels.

The tracker executable was built from a scratch copy of the spike at `081f4bba`. Its original `closed.rs` and `wedge.rs` match the wavefront base byte for byte. I overlaid those two owned files and the new `closed_distance.rs` in the candidate copy. The tracker does not contain the continuous bite proof, so it gets no proof overlay. Both baseline and candidate scratch drivers use the same prefix-replay harness in their local `main.rs`. Neither tracked main, nor the read-only tracker worktree, was edited.

The case set covers Bracket L2, Mold L11/L12 and Manifold L2/L3/L5/L6. L5/L6 lead one Box repeat. L3/L2 lead the fastest whole-Manifold repeat and were added to exercise both rankings. Targeted coupons are d base, e mirror, f base and p mirror. Canonical JSON identity strips recorded wall-clock fields and retains poses, tags, gaps, residue details, the cut-coverage maps and every other non-timing field. Production NC and the full all-level/coupon gates remain Box checks.
| Target level | Wavefront default | Wavefront + link choice | Tracker Auto + bridges + link choice | Wavefront + link choice + bites |
| --- | ---: | ---: | ---: | ---: |
| Bracket L2 | 2.239 → 2.066 (-7.7%) | 2.430 → 2.276 (-6.4%) | 6.325 → 5.921 (-6.4%) | — |
| Manifold L2 | 41.061 → 16.782 (-59.1%) | 42.536 → 18.301 (-57.0%) | 36.562 → 16.323 (-55.4%) | — |
| Manifold L3 | 46.817 → 21.860 (-53.3%) | 48.084 → 23.968 (-50.2%) | 42.442 → 18.076 (-57.4%) | — |
| Manifold L5 | 33.485 → 14.240 (-57.5%) | 36.154 → 16.935 (-53.2%) | 36.292 → 15.684 (-56.8%) | — |
| Manifold L6 | 32.007 → 14.147 (-55.8%) | 35.165 → 17.311 (-50.8%) | 34.935 → 16.261 (-53.5%) | — |
| Mold L11 | 33.410 → 33.613 (+0.6%) | 36.238 → 36.292 (+0.1%) | 17.657 → 17.620 (-0.2%) | 604.827 → 423.756 (-29.9%) |
| Mold L12 | 22.777 → 22.873 (+0.4%) | 27.073 → 27.093 (+0.1%) | 15.349 → 15.191 (-1.0%) | 102.240 → 100.815 (-1.4%) |

| Scoped sample total | Wavefront default | Wavefront + link choice | Tracker Auto + bridges + link choice | Wavefront + link choice + bites |
| --- | ---: | ---: | ---: | ---: |
| Bracket | 2.239 → 2.066 (-7.7%) | 2.430 → 2.276 (-6.4%) | 6.325 → 5.921 (-6.4%) | — |
| Manifold | 153.370 → 67.028 (-56.3%) | 161.939 → 76.513 (-52.8%) | 150.230 → 66.345 (-55.8%) | — |
| Mold | 56.187 → 56.486 (+0.5%) | 63.312 → 63.385 (+0.1%) | 33.005 → 32.812 (-0.6%) | 707.067 → 524.571 (-25.8%) |

### Targeted top-ten profiles

#### Bracket

**off** · 103 sampled stacks

| Rank | Exclusive leaf symbol | Share |
| ---: | --- | ---: |
| 1 | `s5::plan::material::Material::residue_cells (fold)` | 10.68% |
| 2 | `s5::plan::material::Material::clear_capsule (try_fold)` | 6.80% |
| 3 | `<s5::plan::field::Polygon>::contains_chord_with_tolerance` | 6.80% |
| 4 | `<s5::plan::material::Material>::stamp_with` | 6.80% |
| 5 | `core::slice::sort::unstable::quicksort::quicksort::<usize, <usize as core::cmp::PartialOrd>::lt>` | 6.80% |
| 6 | `<s5::plan::material::Material>::clear_capsule` | 5.83% |
| 7 | `s5::plan::material::Material::clear_capsule (any)` | 5.83% |
| 8 | `<s5::plan::field::Polygon>::contains` | 5.83% |
| 9 | `<s5::plan::material::Material>::occupied` | 5.83% |
| 10 | `s5::plan::field::Polygon::any_edge_in (any)` | 4.85% |

**link** · 104 sampled stacks

| Rank | Exclusive leaf symbol | Share |
| ---: | --- | ---: |
| 1 | `s5::plan::field::Polygon::any_edge_in (any)` | 11.54% |
| 2 | `s5::plan::material::Material::residue_cells (fold)` | 11.54% |
| 3 | `<s5::plan::field::Polygon>::contains_chord_with_tolerance` | 5.77% |
| 4 | `<s5::plan::material::Material>::stamp_with` | 5.77% |
| 5 | `core::slice::sort::unstable::quicksort::quicksort::<usize, <usize as core::cmp::PartialOrd>::lt>` | 5.77% |
| 6 | `core::num::imp::flt2dec::strategy::dragon::format_exact` | 5.77% |
| 7 | `s5::plan::material::Material::clear_capsule (any)` | 4.81% |
| 8 | `<s5::plan::field::Polygon>::contains` | 3.85% |
| 9 | `<s5::plan::material::Material>::clear_capsule` | 3.85% |
| 10 | `<s5::plan::material::Material>::occupied` | 3.85% |

**tracker** · 285 sampled stacks

| Rank | Exclusive leaf symbol | Share |
| ---: | --- | ---: |
| 1 | `s5::plan::material::Material::residue_cells (fold)` | 21.05% |
| 2 | `_platform_memmove` | 5.96% |
| 3 | `<s5::clearance::ClearedColumns>::clear_arrival` | 4.91% |
| 4 | `s5::plan::material::Material::clear_capsule (any)` | 4.56% |
| 5 | `<s5::plan::material::Material>::occupied` | 4.56% |
| 6 | `<s5::plan::material::Material>::stamp_with` | 4.21% |
| 7 | `<s5::plan::field::Polygon>::contains` | 4.21% |
| 8 | `<s5::eval::grid::Mask>::stamp` | 2.46% |
| 9 | `s5::plan::field::Polygon::any_edge_in (try_fold)` | 2.46% |
| 10 | `core::num::imp::flt2dec::strategy::dragon::format_exact` | 2.46% |

#### Manifold

**off** · 3176 sampled stacks

| Rank | Exclusive leaf symbol | Share |
| ---: | --- | ---: |
| 1 | `wedge::measure / residue_near (iterator fold)` | 19.74% |
| 2 | `<s5::plan::wavefront::closed::distance_test::Capsule>::contains` | 12.25% |
| 3 | `s5::plan::wavefront::closed::prepare_spans` | 8.91% |
| 4 | `s5::plan::material::Material::residue_cells (fold)` | 5.79% |
| 5 | `s5::plan::field::intersection_parameters` | 5.38% |
| 6 | `core::slice::sort::unstable::quicksort::quicksort::<usize, <usize as core::cmp::PartialOrd>::lt>` | 4.69% |
| 7 | `<alloc::vec::Vec<f64>>::extend_trusted::<core::iter::adapters::flatten::Flatten<core::option::IntoIter<[f64; 2]>>>` | 3.94% |
| 8 | `<s5::plan::material::Material>::stamp_with` | 3.81% |
| 9 | `s5::plan::wavefront::passes::clip::<s5::plan::wavefront::closed::next::{closure#1}::{closure#0}>` | 3.05% |
| 10 | `s5::plan::field::Polygon::any_edge_in (any)` | 2.90% |

**link** · 3631 sampled stacks

| Rank | Exclusive leaf symbol | Share |
| ---: | --- | ---: |
| 1 | `wedge::measure / residue_near (iterator fold)` | 16.44% |
| 2 | `<s5::plan::wavefront::closed::distance_test::Capsule>::contains` | 10.30% |
| 3 | `s5::plan::wavefront::closed::prepare_spans` | 6.53% |
| 4 | `s5::plan::material::Material::residue_cells (fold)` | 5.59% |
| 5 | `core::slice::sort::unstable::quicksort::quicksort::<usize, <usize as core::cmp::PartialOrd>::lt>` | 4.65% |
| 6 | `core::num::imp::flt2dec::strategy::dragon::format_exact` | 4.63% |
| 7 | `s5::plan::field::intersection_parameters` | 4.52% |
| 8 | `<s5::plan::material::Material>::stamp_with` | 3.72% |
| 9 | `<alloc::vec::Vec<f64>>::extend_trusted::<core::iter::adapters::flatten::Flatten<core::option::IntoIter<[f64; 2]>>>` | 3.50% |
| 10 | `s5::plan::field::Polygon::any_edge_in (any)` | 2.97% |

**tracker** · 3149 sampled stacks

| Rank | Exclusive leaf symbol | Share |
| ---: | --- | ---: |
| 1 | `s5::plan::material::Material::residue_in_box (fold)` | 18.89% |
| 2 | `s5::plan::material::Material::residue_cells (fold)` | 15.12% |
| 3 | `<s5::plan::wavefront::closed::distance_test::Capsule>::contains` | 12.16% |
| 4 | `_platform_memmove` | 5.49% |
| 5 | `s5::plan::field::intersection_parameters` | 4.41% |
| 6 | `<alloc::vec::Vec<f64>>::extend_trusted::<core::iter::adapters::flatten::Flatten<core::option::IntoIter<[f64; 2]>>>` | 4.03% |
| 7 | `<s5::plan::material::Material>::stamp_with` | 3.68% |
| 8 | `s5::plan::field::Polygon::any_edge_in (any)` | 3.02% |
| 9 | `<s5::plan::material::Material>::occupied` | 2.70% |
| 10 | `s5::plan::wavefront::passes::clip::<s5::plan::wavefront::closed::next::{closure#1}::{closure#0}>` | 2.51% |

#### Mold

**off** · 2684 sampled stacks

| Rank | Exclusive leaf symbol | Share |
| ---: | --- | ---: |
| 1 | `<s5::plan::material::Material>::occupied` | 14.05% |
| 2 | `s5::plan::field::Polygon::any_edge_in (any)` | 10.54% |
| 3 | `s5::plan::material::Material::clear_capsule (any)` | 8.49% |
| 4 | `<s5::plan::material::Material>::stamp_with` | 7.97% |
| 5 | `s5::plan::material::Material::clear_capsule (try_fold)` | 7.53% |
| 6 | `core::slice::sort::unstable::quicksort::quicksort::<usize, <usize as core::cmp::PartialOrd>::lt>` | 5.55% |
| 7 | `<s5::plan::field::Polygon>::contains` | 5.33% |
| 8 | `s5::plan::material::Material::residue_cells (fold)` | 4.32% |
| 9 | `<s5::plan::field::Polygon>::contains_chord_with_tolerance` | 2.87% |
| 10 | `s5::plan::field::Polygon::any_edge_in (try_fold)` | 2.24% |

**link** · 3011 sampled stacks

| Rank | Exclusive leaf symbol | Share |
| ---: | --- | ---: |
| 1 | `<s5::plan::material::Material>::occupied` | 12.39% |
| 2 | `s5::plan::field::Polygon::any_edge_in (any)` | 8.77% |
| 3 | `s5::plan::material::Material::clear_capsule (any)` | 8.47% |
| 4 | `<s5::plan::material::Material>::stamp_with` | 7.57% |
| 5 | `s5::plan::material::Material::clear_capsule (try_fold)` | 6.91% |
| 6 | `core::slice::sort::unstable::quicksort::quicksort::<usize, <usize as core::cmp::PartialOrd>::lt>` | 5.18% |
| 7 | `s5::plan::material::Material::residue_cells (fold)` | 4.35% |
| 8 | `<s5::plan::field::Polygon>::contains` | 4.32% |
| 9 | `core::num::imp::flt2dec::strategy::dragon::format_exact` | 4.09% |
| 10 | `<s5::plan::field::Polygon>::contains_chord_with_tolerance` | 2.42% |

**tracker** · 1556 sampled stacks

| Rank | Exclusive leaf symbol | Share |
| ---: | --- | ---: |
| 1 | `<s5::plan::material::Material>::stamp_with` | 9.77% |
| 2 | `<s5::plan::material::Material>::occupied` | 9.64% |
| 3 | `s5::plan::field::Polygon::any_edge_in (any)` | 7.01% |
| 4 | `s5::plan::material::Material::clear_capsule (any)` | 6.43% |
| 5 | `s5::plan::material::Material::residue_cells (fold)` | 6.30% |
| 6 | `s5::plan::material::Material::clear_capsule (try_fold)` | 4.24% |
| 7 | `<s5::clearance::ClearedColumns>::clear_arrival` | 3.98% |
| 8 | `<s5::plan::field::Polygon>::contains` | 2.96% |
| 9 | `core::num::imp::flt2dec::strategy::dragon::format_exact` | 2.63% |
| 10 | `<s5::plan::field::Polygon>::contains_chord_with_tolerance` | 2.51% |

**bites** · 24977 sampled stacks

| Rank | Exclusive leaf symbol | Share |
| ---: | --- | ---: |
| 1 | `<s5::plan::continuous_cut::ChordProof>::bound` | 19.07% |
| 2 | `<s5::plan::continuous_cut::Region>::membership` | 19.03% |
| 3 | `s5::plan::continuous_cut::Sweep (any)` | 10.41% |
| 4 | `<s5::clearance::ClearedColumns>::point_clear` | 10.09% |
| 5 | `s5::plan::continuous_cut::sweep_tree::SweepTree::visit` | 3.93% |
| 6 | `s5::plan::continuous_cut::Sweep (try_fold)` | 2.73% |
| 7 | `<s5::plan::material::Material>::occupied` | 2.72% |
| 8 | `s5::plan::field::Polygon::any_edge_in (any)` | 2.33% |
| 9 | `s5::plan::material::Material::clear_capsule (any)` | 2.09% |
| 10 | `<s5::plan::material::Material>::stamp_with` | 1.78% |


The percentages above are exclusive sampled leaf shares, with Rust symbols shortened for readability. [Full symbol names and counts](/private/tmp/s5-run45/profiles.csv) · [CPU receipts and sample captures](/private/tmp/s5-run45/results)

## Post-bite Mold L11 diagnosis

This slowdown is mainly in the owned continuous proof. The wall-span caller goes through `arrival::check_continuous_trial` and certifies trial chords against the stamped history. Its Run 45 baseline was **604.827 CPU s**, byte-identical outside clocks to the Run 44 path. Sweep-tree shortlists, exact history memoisation and the load short-circuit saved **181.072 CPU s (29.9%)**, with all ten bite strokes, posted mappings and the rest of the non-clock output byte-identical.

The slowdown is **partly addressed**. The optimized L11 bites replay still takes **423.756 CPU s**. On its 20,180 sampled stacks, `ChordProof::bound` accounts for 23.6%, `Region::membership` for 23.5%, sweep predicate iteration for 12.4%, and sweep-tree traversal for 4.9%. The sweep work is in the owned code. `ClearedColumns::point_clear` accounts for 6.2%. The box-owned wall caller is the entry point for the hot trial loop and is untouched. Mold L12 bites time is 102.240 → 100.815 CPU s. The ordinary Mold timings are essentially flat in this targeted replay.

## Identity and Box handoff

**31/31 non-timing output pairs are byte-identical.** This includes 23 level/configuration pairs across all seven targets, both Mold bites-on paths, and eight coupon pairs. The requested p mirror default and link-choice checks both match. An additional p mirror bites-on baseline was stopped after about two CPU minutes to keep the Mac focused on the requested levels. The worktree passed `cargo check --locked --offline -j 4`. The two focused tests for boundary comparisons and exact memo keys passed. [Per-case hashes](/private/tmp/s5-run45/parity.json) · [Focused test output](/private/tmp/s5-run45/focused-tests.log)

Changes are in `wavefront/closed.rs`, `wavefront/wedge.rs`, new `wavefront/closed_distance.rs`, `continuous_cut.rs`, and new `continuous_cut/{memo,sweep_tree}.rs`. The only wiring is within those owned files. There are no box-owned or production source edits. The read-only tracker stays at `081f4bba`. The fixture-literal scan found zero matches. No commit was made.

On the Box, run the 64-coupon matrix and 37-level byte-identity with the full chronological schedules. Include p mirror with bites on for its known continuous-engagement witness. Then run the pinned production camcheck for Bracket, Mold and Manifold and the full serial timing matrix for wavefront default, wavefront with link choice, and Tracker Auto with bridges and link choice. Compare the complete operation CPU totals with the existing 3 / 5 / 3 s budgets and preserve the all-level posting, six zero gates and independent direction/load checks. Profile Mold L11 with bites and link choice on against the new baseline so the remaining angular and polygon work can be separated from scheduled-stock arrival costs.
