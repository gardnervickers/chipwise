# S5 run 48 · Fallback and wall-finisher cost

Mac base `46c14921`. The Mac spike sources at the base match Run 46. The separate Box timing copy starts at `081f4bba`. The three Run 48 files passed the clean-apply check on that tip. The Box timing comparison applies this patch alone. The earlier Run 45 and 46 changes to the Box code are outside this comparison. The archived tracker used for Run 45 parity remains a separate reference. [Exact applied file list](/private/tmp/s5-run48/overlay-applied.txt)

## 1. Wedge measurements

The pre-change Box trace counts live cell visits and actual segment predicates. Repeats require the same recorded stock revision and the same directed suffix geometry. The trace compares two hashes of the raw coordinate bits. An idempotent stamp can still advance the recorded stock revision, so this is a lower bound. Visit counts below include attempts that did not commit a pass.

| Scope | Calls | Calls / posted pass tag | Visits with calls / max per visit | Live cells / call p50 / p95 | Segment predicates total / avg per call | Same-geometry and stock repeats |
|---|---:|---:|---:|---:|---:|---:|
| Bracket whole | 282 | 1.8 | 52 / 6 | 12,374 / 13,476 | 368,166,472 / 1,305,555 | 2 (0.7%) |
| Mold L11 | 2 | 0.0 | 2 / 1 | 374 / 373 | 37,212 / 18,606 | 0 (0.0%) |
| Manifold L2 | 38,483 | 663.5 | 4 / 38,480 | 11,996 / 14,145 | 8,251,234,306 / 214,412 | 18,349 (47.7%) |
| Manifold L3 | 46,831 | 851.5 | 5 / 46,827 | 12,098 / 14,124 | 9,836,688,003 / 210,047 | 23,431 (50.0%) |

The L2 and L3 terminal finishers account for 38,480 and 46,827 calls. Their dominant caller tracked a leftover only if it had the finishing-ceiling stop reason and could still become the first reported gap. The old path walked the stock for all outcomes, including candidates that had no swept start. Of the two levels' 18.09 billion segment tests, only 71.07 million (0.39%) were on queries with the finishing-ceiling reason, even before the first-gap and candidate-ranking checks.

Gap reporting now declares what each caller actually consumes. Rim, scheduled-wall and shaving callers ask for no gap. The terminal corner search asks for the first finishing-ceiling gap while it has no selected cut. A pocket wedge retains the accepted normal trial's gap, or the allowance retry's gap if the normal trial failed. Split wall recovery retains the first allowance gap and preserves full diagnostics with the existing trace enabled. A requested gap still uses the original stock, capsule predicate, cell order, centroid and reason. Trial ranking sees the same trials.

## 2. Same-chord certificates

Run 45's memo is for the continuous sweep proof after bites. It keys on a committed sweep generation, the ordered pending-sweep branch, directed endpoints and ceiling. `arrival::check_continuous_trial` returns early without bite receipts. The 1,143 repeated tracker-visit calls in Run 47 were recorded at `Search::check_peak` and `Planner::advance`. They are outside that memo.

A safe hook belongs after geometry and crossing checks in `motion.rs::Planner::advance` and at the section/scheduled-stock certificate boundary in the Box's `stepper.rs::Search::check_peak`. The cache must distinguish the raster and its recent analytic discs, the scheduled swept history where applicable, directed endpoints, limit and probe mode. A hit still has to reproduce accepted stock stamps, rollback semantics and the work and guard receipts. Caching the whole call by chord and stock would also have to account for preceding tangent and committed crossing history. Those hooks fall outside this run's edit scope, so the angular certificates still execute. The shared wedge preflight does reuse the separate, limit-independent swept-start test.

## 3. Wall-finisher attempts

The baseline records certificate stops before ranking. A no-start result is a rejection. Other stop counts can include a certified prefix with a later failure.

| Candidate outcome or stop | Manifold L2 | Manifold L3 |
|---|---:|---:|
| wedge wall run has no cleared start on its climb side | 31,681 | 39,253 |
| centre-domain or protected-stock chord limit | 3,812 | 3,649 |
| material intercepted on the left | 1,889 | 2,365 |
| engagement above normal ceiling | 381 | 563 |
| certified complete | 342 | 489 |
| candidate had no sustained right-side cutting | 193 | 259 |
| engagement above finishing ceiling | 127 | 172 |
| wall recovery exceeds climb or engagement on scheduled stock | 55 | 77 |

The normal and allowance attempts now share resampling and the backwards search for a loaded chord and a swept start. They refer to one committed stock and field. If the shared search gives no start, both attempts still return their original refusal and record their original inventory events. If a start exists, each requested angular and scheduled certificate still runs at its own limit. The same candidates reach ranking in the same order. The change removes a duplicate start search and the unconsumed gap walks, including the no-start branch. It leaves the later certificate search and ranking intact.

A second trace on the output-identical overlay separates outright wall-finisher run refusals from ranked-away trials. This table covers the wedge run certificate and the corner terminal ranking; the preceding table records baseline stops.

| Rejection or replacement at this stage | Manifold L2 | Manifold L3 |
|---|---:|---:|
| wedge wall run has no cleared start on its climb side | 31,681 | 39,253 |
| centre-domain or protected-stock chord limit | 3,482 | 3,251 |
| material intercepted on the left | 1,693 | 2,219 |
| Ranking · no strict stock improvement | 483 | 634 |
| Ranking · below minimum stock removal | 398 | 395 |
| candidate had no sustained right-side cutting | 193 | 259 |
| Ranking · earlier best superseded | 94 | 116 |
| wall recovery exceeds climb or engagement on scheduled stock | 55 | 77 |
| engagement above normal ceiling | 51 | 45 |
| engagement above finishing ceiling | 21 | 16 |
| Ranking · crosses earlier pass | 6 | 0 |

The returned-trial and outright-refusal counts, recombined by stop cause, match the baseline for both levels.

## 4. Closed-front preparation

`prepare_spans` now reuses the crossing-clipped prefix length across leads from the same station. The lead itself is still tested separately. The contour suffix and the committed crossing index are identical across those offers, so the original first crossing, appended points and selection order are preserved. The clipping event still fires for every offer that would record it. `closed::next` already uses the Run 45 shortlist on Mac.

## CPU and wall-finisher cost

Thread-CPU stages use the Run 47 boundaries. Planning covers the core and its decision-making certificates. Posting covers ordering, link construction, axial access and remaining posting work. Verification, replay and artifacts include posted cut checks, committed replay stamps, fine residue diagnostics and JSON. The scope remainder is input, schedule preparation and measurement or process overhead. The serial commands used one Rayon thread under `nice -n 15`. The sample profiler observes the same process.

| Scope | Command CPU before → after (s) | Planning | Posting | Verification, replay and artifacts | Input, preparation and residual |
|---|---:|---:|---:|---:|---:|
| Wavefront Bracket whole | 47.769 → 48.521 | 10.406 → 10.272 | 36.265 → 37.170 | 1.045 → 1.039 | 0.053 → 0.040 |
| Wavefront Mold whole | 68.481 → 68.892 | 57.646 → 58.001 | 9.482 → 9.532 | 1.254 → 1.255 | 0.099 → 0.103 |
| Wavefront Manifold whole | 75.674 → 46.495 | 71.524 → 42.376 | 3.611 → 3.587 | 0.463 → 0.456 | 0.077 → 0.076 |
| Tracker Bracket whole | 13.008 → 11.774 | 12.020 → 10.789 | 0.705 → 0.709 | 0.237 → 0.238 | 0.046 → 0.037 |
| Tracker Mold L11 | 16.271 → 16.208 | 14.322 → 14.281 | 1.722 → 1.701 | 0.214 → 0.214 | 0.013 → 0.011 |
| Tracker Manifold L2 | 36.837 → 11.416 | 36.202 → 10.788 | 0.572 → 0.564 | 0.054 → 0.054 | 0.009 → 0.010 |
| Tracker Manifold L3 | 42.812 → 12.199 | 42.143 → 11.538 | 0.604 → 0.595 | 0.056 → 0.057 | 0.010 → 0.010 |
| Tracker Mold whole | 34.107 → 33.867 | 28.581 → 28.427 | 4.873 → 4.789 | 0.571 → 0.565 | 0.081 → 0.086 |
| Tracker Manifold whole | 197.849 → 64.790 | 192.860 → 59.839 | 4.440 → 4.398 | 0.471 → 0.474 | 0.079 → 0.079 |

| Manifold level | Wall-finisher CPU s before → after | Wedge measurements before → after | Wedge measurement CPU s before → after |
|---|---:|---:|---:|
| 2 | 28.212 → 2.781 | 38,483 → 73 | 25.030 → 0.079 |
| 3 | 34.286 → 3.647 | 46,831 → 94 | 30.168 → 0.103 |

The measured angular-certificate call counts match before and after: 619 stepper and 220,279 wavefront calls on L2, and 625 stepper and 223,513 wavefront calls on L3.

### Top ten after

Exclusive stack samples at 19 ms. The scoped tracker stacks cover the chronological prefixes through Mold L11 and Manifold L3. The whole-schedule captures are labeled separately.

**wave-after · bracket** · 2,311 samples

| Rank | Symbol | Share |
|---:|---|---:|
| 1 | `quicksort<usize>` | 27.5% |
| 2 | `s5::clearance::axial_geometry::covers` | 8.7% |
| 3 | `small_sort_network<usize>` | 7.2% |
| 4 | `madvise` | 5.3% |
| 5 | `quicksort<f64>` | 5.1% |
| 6 | `<alloc::vec::Vec<usize>>::dedup_by::<<alloc::vec::Vec<usize>>::dedup::{closure#0}>` | 3.4% |
| 7 | `<s5::plan::material::Material>::occupied` | 3.4% |
| 8 | `small_sort_network<f64>` | 2.8% |
| 9 | `<&mut <s5::clearance::ClearedColumns>::classify_axial_access::{closure#5} as core::ops::function::FnMut<(usize,)>>::call_mut` | 2.6% |
| 10 | `clear_capsule row predicate` | 2.6% |

**wave-after · mold** · 3,277 samples

| Rank | Symbol | Share |
|---:|---|---:|
| 1 | `<s5::plan::material::Material>::occupied` | 16.9% |
| 2 | `clear_capsule row predicate` | 10.4% |
| 3 | `protected edge predicate` | 9.9% |
| 4 | `clear_capsule row walk` | 8.1% |
| 5 | `quicksort<usize>` | 6.7% |
| 6 | `<s5::plan::field::Polygon>::contains` | 5.3% |
| 7 | `<s5::plan::material::Material>::stamp_with` | 4.2% |
| 8 | `<s5::plan::material::Material>::clear_capsule` | 3.1% |
| 9 | `<s5::plan::field::Polygon>::contains_chord_with_tolerance` | 2.9% |
| 10 | `<s5::plan::field::Field>::clears_protected_chord` | 2.3% |

**wave-after · manifold** · 2,211 samples

| Rank | Symbol | Share |
|---:|---|---:|
| 1 | `<s5::plan::material::Material>::occupied` | 11.7% |
| 2 | `quicksort<usize>` | 11.3% |
| 3 | `s5::plan::field::intersection_parameters` | 8.1% |
| 4 | `Vec<f64>::extend_trusted` | 7.4% |
| 5 | `<s5::plan::material::Material>::stamp_with` | 6.6% |
| 6 | `protected edge predicate` | 6.1% |
| 7 | `s5::plan::wavefront::passes::clip::<s5::plan::wavefront::closed::next::{closure#1}::{closure#0}>` | 4.9% |
| 8 | `_platform_memmove` | 3.1% |
| 9 | `clear_capsule row predicate` | 2.9% |
| 10 | `<s5::plan::field::Polygon>::contains` | 2.9% |

**tracker-overlay-after · bracket** · 566 samples

| Rank | Symbol | Share |
|---:|---|---:|
| 1 | `Material::residue_cells count` | 21.4% |
| 2 | `<s5::plan::material::Material>::occupied` | 12.9% |
| 3 | `<s5::plan::material::Material>::stamp_with` | 12.0% |
| 4 | `clear_capsule row predicate` | 3.2% |
| 5 | `clear_capsule row walk` | 3.2% |
| 6 | `<s5::eval::grid::Mask>::stamp` | 3.2% |
| 7 | `<s5::clearance::ClearedColumns>::point_clear` | 3.2% |
| 8 | `_platform_memmove` | 3.0% |
| 9 | `<s5::clearance::ClearedColumns>::clear_arrival` | 2.1% |
| 10 | `hypot` | 2.1% |

**tracker-overlay-after · mold** · 918 samples

| Rank | Symbol | Share |
|---:|---|---:|
| 1 | `<s5::plan::material::Material>::stamp_with` | 11.2% |
| 2 | `<s5::plan::material::Material>::occupied` | 8.8% |
| 3 | `Material::residue_cells count` | 6.4% |
| 4 | `protected edge predicate` | 6.3% |
| 5 | `clear_capsule row predicate` | 4.8% |
| 6 | `clear_capsule row walk` | 4.8% |
| 7 | `<s5::clearance::ClearedColumns>::point_clear` | 3.5% |
| 8 | `<s5::plan::field::Polygon>::contains` | 3.2% |
| 9 | `<s5::eval::grid::Mask>::stamp` | 2.6% |
| 10 | `<s5::plan::field::Polygon>::contains_chord_with_tolerance` | 2.1% |

**tracker-overlay-after · manifold** · 1,581 samples

| Rank | Symbol | Share |
|---:|---|---:|
| 1 | `Material::residue_cells count` | 27.3% |
| 2 | `Vec<f64>::extend_trusted` | 6.7% |
| 3 | `<s5::plan::material::Material>::stamp_with` | 6.3% |
| 4 | `s5::plan::field::intersection_parameters` | 5.8% |
| 5 | `_platform_memmove` | 5.1% |
| 6 | `protected edge predicate` | 4.5% |
| 7 | `<s5::plan::material::Material>::occupied` | 3.5% |
| 8 | `s5::plan::wavefront::passes::clip::<s5::plan::wavefront::closed::next::{closure#0}::{closure#0}>` | 3.5% |
| 9 | `<s5::plan::material::Material>::try_sweep::<s5::plan::motion::CutRejection, core::iter::adapters::map::Map<core::ops::range::Ra…` | 2.7% |
| 10 | `clear_capsule row walk` | 2.0% |

**tracker-overlay-full · mold** · 1,618 samples

| Rank | Symbol | Share |
|---:|---|---:|
| 1 | `<s5::plan::material::Material>::occupied` | 10.6% |
| 2 | `<s5::plan::material::Material>::stamp_with` | 10.1% |
| 3 | `clear_capsule row predicate` | 6.6% |
| 4 | `Material::residue_cells count` | 6.3% |
| 5 | `clear_capsule row walk` | 6.2% |
| 6 | `protected edge predicate` | 5.9% |
| 7 | `<s5::clearance::ClearedColumns>::clear_arrival` | 3.3% |
| 8 | `<s5::plan::field::Polygon>::contains` | 3.3% |
| 9 | `<s5::clearance::ClearedColumns>::point_clear` | 2.2% |
| 10 | `<s5::eval::grid::Mask>::stamp` | 2.1% |

**tracker-overlay-full · manifold** · 3,081 samples

| Rank | Symbol | Share |
|---:|---|---:|
| 1 | `Material::residue_cells count` | 24.0% |
| 2 | `_platform_memmove` | 6.9% |
| 3 | `s5::plan::field::intersection_parameters` | 6.6% |
| 4 | `<s5::plan::material::Material>::stamp_with` | 5.9% |
| 5 | `Vec<f64>::extend_trusted` | 5.2% |
| 6 | `<s5::plan::material::Material>::occupied` | 4.1% |
| 7 | `s5::plan::wavefront::passes::clip::<s5::plan::wavefront::closed::next::{closure#0}::{closure#0}>` | 3.7% |
| 8 | `protected edge predicate` | 3.4% |
| 9 | `<s5::plan::material::Material>::try_sweep::<s5::plan::motion::CutRejection, core::iter::adapters::map::Map<core::ops::range::Ra…` | 2.5% |
| 10 | `<s5::plan::field::Polygon>::contains` | 2.1% |

[Full symbols](/private/tmp/s5-run48/top-ten.csv) · [Profile and timing receipts](/private/tmp/s5-run48/results)

## Verification and Box handoff

The scope patch touches `wedge.rs`, `closed_corner.rs` and `closed.rs`. The tracker timing copy uses the three-file patch on the Box tip and scratch-only clocks and counters.

- Run 45 level/configuration and coupon pairs matched on 31/31 pairs. [Hashes](/private/tmp/s5-run48/parity.json)

- Whole wavefront and scoped Box schedule levels matched on 77/77 pairs. [Hashes](/private/tmp/s5-run48/schedule-parity.json)

The Box should run whole chronological tracker parity on its resolved branch, the full 64-variant coupon matrix, posted coverage, pinned production camcheck and independent replay. The largest remaining exclusive symbol on the scoped Box Manifold run is whole-residue counting at 27.3%. The Run 46 population count is the relevant existing change for this symbol. Repeat the split on the resolved overlay to measure its interaction with the Run 48 fold. Review any proposed angular-cache hooks separately against the stock and receipt invariants above.
