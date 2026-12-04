# S5 run 49 · Mold Tracker and owned fallback costs

Mac code starts at `e13e7910` (Run 48). Tracker Auto uses `S5_LEVEL_TRACK=1 S5_LEVEL_FAMILY=auto S5_LEVEL_BRIDGES=1 S5_LINK_CHOICE=1`. Wavefront uses all experiment flags off, and both whole-sample timing modes leave bites off. Builds use the project Nix shell, offline Cargo at four jobs, four test threads and one Rayon thread. The unchanged production sources and integration branch are read-only for the run.

## 1. Mold Tracker Auto

These are planning CPU scopes from the whole chronological run. Fallback includes the wavefront region and wall handoffs. It includes Box callees such as the scalar field, angular certificate and axial access proof. Tracker visits include any nested local handoff that could not be split. The last column is exclusive CPU for the instrumented owned functions within planning. It provides a lower bound on source ownership. CPU outside both path scopes includes setup, entry and state propagation.

| Level | Planning s before → after | Fallback path s (% before) | Tracker visits s (% before) | Outside both before s | Owned fallback scopes s | Box kernels inside fallback s |
|---:|---:|---:|---:|---:|---:|---:|
| L0 | 0.057 → 0.060 | 0.004 (7%) | 0.037 (66%) | 0.016 | 0.000 | 0.003 |
| L1 | 0.063 → 0.066 | 0.012 (19%) | 0.039 (62%) | 0.011 | 0.000 | 0.011 |
| L2 | 0.079 → 0.083 | 0.036 (46%) | 0.031 (39%) | 0.012 | 0.005 | 0.013 |
| L3 | 1.049 → 1.099 | 0.259 (25%) | 0.712 (68%) | 0.078 | 0.061 | 0.161 |
| L4 | 0.032 → 0.034 | 0.000 (0%) | 0.027 (83%) | 0.005 | 0.000 | 0.000 |
| L5 | 0.027 → 0.027 | 0.007 (27%) | 0.014 (51%) | 0.006 | 0.001 | 0.005 |
| L6 | 0.721 → 0.738 | 0.068 (9%) | 0.622 (86%) | 0.031 | 0.000 | 0.052 |
| L7 | 0.022 → 0.022 | 0.010 (46%) | 0.007 (30%) | 0.005 | 0.001 | 0.008 |
| L8 | 0.029 → 0.029 | 0.011 (37%) | 0.006 (21%) | 0.012 | 0.001 | 0.008 |
| L9 | 0.015 → 0.015 | 0.006 (37%) | 0.000 (0%) | 0.010 | 0.001 | 0.003 |
| L10 | 0.014 → 0.014 | 0.002 (16%) | 0.000 (0%) | 0.012 | 0.000 | 0.002 |
| L11 | 14.030 → 13.603 | 12.216 (87%) | 1.734 (12%) | 0.081 | 1.247 | 9.604 |
| L12 | 11.636 → 11.768 | 11.452 (98%) | 0.151 (1%) | 0.033 | 0.329 | 9.971 |
| L13 | 0.109 → 0.108 | 0.091 (84%) | 0.000 (0%) | 0.017 | 0.019 | 0.045 |
| L14 | 0.038 → 0.037 | 0.004 (10%) | 0.000 (0%) | 0.034 | 0.000 | 0.003 |
| L15 | 0.023 → 0.022 | 0.000 (0%) | 0.000 (0%) | 0.023 | 0.000 | 0.000 |
| L16 | 0.007 → 0.007 | 0.000 (0%) | 0.000 (0%) | 0.007 | 0.000 | 0.000 |
| L17 | 0.181 → 0.175 | 0.055 (31%) | 0.111 (61%) | 0.015 | 0.024 | 0.010 |
| **Whole Mold** | **28.131 → 27.907** | **24.233 (86%)** | **3.490 (12%)** | **0.408** | **1.689** | **19.898** |

L11 and L12 dominate the fallback. The largest L11 fallback scopes by exclusive CPU were the Box scalar step (`next_wavefront`, 4.353 s), the Box section certificate (`Planner::advance`, 3.056 s), and axial access across callers (2.143 s). The largest owned inclusive scope was `arrival::certify_wall_travel` (2.698 s). On L11 the stock-prefix survey counted 4,953 axial access checks inside this function. The survey's coordinate and ordered-prefix keys identified 2,066 repeats. The candidate's full ordered-prefix key confirmed the same count. The survey found zero additional early refusals from climb across those checks. Predicates therefore retain their order.

`arrival_stock.rs` interns the tentative sweep prefix against the committed chronological stock. The key includes the ordered directed endpoints, XYZ bit patterns and move kinds. Axial results also include landing and depth bits. A committed append or rewind clears the memo. A cloned replay starts with an empty memo. The bounded cache falls back to the original proof. An arrival or wall trial materialises its chronological stock and replays queued stamps only when a certificate reads it. The stock gets the original stamps in the original order before each read.

On L11 the candidate served 2,066 cached results and ran 2,887 original proofs. Wall-travel CPU fell from 2.698 to 2.060 s. The timed build includes clocks on cache hits and materialisation. See the whole-run row for the smaller end-to-end change.

## 2. Bracket axial checks at posting

| Caller | Wavefront default calls / CPU s | Tracker Auto + links calls / CPU s |
|---|---:|---:|
| `motion::recover_open_lead` | 158,376 / 23.3048 | 107 / 0.0050 |
| `clearance::fed_strip` endpoint | 3,318 / 12.5129 | 11,322 / 0.1238 |
| All posting axial callers | 170,535 / 36.9123 | 12,499 / 0.1324 |

Tracker calls both paths. The costly call sites and the axial predicate belong to Box files. Tracker spends roughly a tenth of a second there. The proposed Box hook is to short-circuit the eager `clear_fed` calculation in `motion.rs::certify_links` when the inflated capsule has already cleared, if its call-site trace confirms it feeds the expensive `fed_strip` site. `recover_open_lead` needs a separate measurement of rejected lead candidates and repeated predicates before changing candidate order or filters.

## 3. Other owned planning work

`closed::certify_travel` and `arrival::certify_wall_travel` can skip the clearance predicate on chords already marked as cuts. They replay through the last unresolved travel chord, with all preceding cut stamps. Later mutations to the temporary raster cannot influence that earlier verdict. `closed::next` reuses the certified lap or selected span's residue. Structural and finishing-budget tests run before the expensive count. Span ranking still uses body residue and outer ranking still sees the stock after a successful departure. `wedge::recover_wall` skips a removal fold when an existing continuation always outranks a candidate that needs a fresh arrival. Arrival calls for ranked-away spans still run because their route searches consume the shared budget.

| Tracker sample | Function | Calls before → after | Inclusive CPU s before → after |
|---|---|---:|---:|
| Bracket | `wedge::recover_wall` | 153 → 153 | 3.439 → 3.255 |
| Bracket | `arrival wall travel` | 927 → 927 | 1.359 → 1.155 |
| Bracket | `wedge::scheduled_wall` | 58 → 58 | 1.351 → 1.147 |
| Bracket | `closed::next` | 26 → 26 | 0.000 → 0.000 |
| Mold | `arrival wall travel` | 342 → 342 | 4.469 → 3.837 |
| Mold | `wedge::recover_wall` | 158 → 158 | 1.617 → 1.580 |
| Mold | `wedge::scheduled_wall` | 172 → 172 | 3.093 → 2.474 |
| Mold | `closed::next` | 375 → 375 | 0.217 → 0.220 |
| Manifold | `closed::prepare_spans` | 3,153 → 3,153 | 17.772 → 12.226 |
| Manifold | `closed::next` | 1,076 → 1,076 | 28.131 → 22.833 |
| Manifold | `closed::finish_walls` | 10 → 10 | 17.386 → 10.012 |
| Manifold | `wedge::recover_wall` | 3,546 → 3,546 | 1.075 → 1.077 |

## Whole-sample CPU

CPU seconds with one Rayon thread, `nice -n 15`, under the Run 47 phase clocks. Posting includes link choice and decision-making access proofs. Verification, replay and artifacts include posted checks, chronological posting replay, fine-residue metrics and receipt writing. Replay used as a planning certificate is part of planning. Remainder is input, schedule preparation and unscoped process overhead. The sampler observed one planner at a time. These are single observations per configuration.

| Planner | Sample | Command s | Planning s | Posting s | Verification, replay, artifacts s | Remainder s | Planning budget |
|---|---|---:|---:|---:|---:|---:|---:|
| Tracker Auto + links | Bracket | 12.052 → 11.330 | 11.096 → 10.324 | 0.692 → 0.731 | 0.229 → 0.240 | 0.035 → 0.035 | 3 s (3.4×) |
| Tracker Auto + links | Mold | 33.461 → 33.419 | 28.131 → 27.907 | 4.702 → 4.860 | 0.549 → 0.570 | 0.079 → 0.083 | 5 s (5.6×) |
| Tracker Auto + links | Manifold | 64.586 → 51.754 | 59.646 → 46.711 | 4.397 → 4.487 | 0.465 → 0.474 | 0.078 → 0.082 | 3 s (15.6×) |
| Wavefront default | Bracket | 48.521 → 47.580 | 10.272 → 10.252 | 37.170 → 36.252 | 1.039 → 1.036 | 0.040 → 0.041 | — |
| Wavefront default | Mold | 68.892 → 67.963 | 58.001 → 57.314 | 9.532 → 9.305 | 1.255 → 1.243 | 0.103 → 0.101 | — |
| Wavefront default | Manifold | 46.495 → 44.781 | 42.376 → 40.622 | 3.587 → 3.624 | 0.456 → 0.459 | 0.076 → 0.077 | — |

Tracker before uses the fresh instrumented control on Box + Run 48. Wavefront before uses the Run 48 sample and phase receipts on the same source baseline and flags.

## After profiles

These are exclusive, whole-command samples at 19 ms. For the remaining Box work, the table below estimates planning CPU separately. Full symbols and sample counts are in the CSV.

| Mode | Sample | Rank | Symbol | Share |
|---|---|---:|---|---:|
| tracker-after | Bracket | 1 | `Material::residue_cells count` | 23.3% |
| tracker-after | Bracket | 2 | `<s5::plan::material::Material>::stamp_with` | 13.1% |
| tracker-after | Bracket | 3 | `<s5::plan::material::Material>::occupied` | 11.6% |
| tracker-after | Bracket | 4 | `<s5::plan::field::Polygon>::contains` | 3.7% |
| tracker-after | Bracket | 5 | `<s5::eval::grid::Mask>::stamp` | 3.4% |
| tracker-after | Bracket | 6 | `clear_capsule row predicate` | 3.0% |
| tracker-after | Bracket | 7 | `<s5::clearance::ClearedColumns>::point_clear` | 2.8% |
| tracker-after | Bracket | 8 | `clear_capsule row walk` | 1.9% |
| tracker-after | Bracket | 9 | `DYLD-STUB$$hypot` | 1.7% |
| tracker-after | Bracket | 10 | `protected edge predicate` | 1.7% |
| tracker-after | Mold | 1 | `<s5::plan::material::Material>::stamp_with` | 10.2% |
| tracker-after | Mold | 2 | `<s5::plan::material::Material>::occupied` | 9.5% |
| tracker-after | Mold | 3 | `Material::residue_cells count` | 7.7% |
| tracker-after | Mold | 4 | `protected edge predicate` | 6.8% |
| tracker-after | Mold | 5 | `clear_capsule row walk` | 5.7% |
| tracker-after | Mold | 6 | `clear_capsule row predicate` | 5.6% |
| tracker-after | Mold | 7 | `<s5::plan::field::Polygon>::contains` | 3.6% |
| tracker-after | Mold | 8 | `<s5::clearance::ClearedColumns>::clear_arrival` | 2.5% |
| tracker-after | Mold | 9 | `<s5::eval::grid::Mask>::stamp` | 2.0% |
| tracker-after | Mold | 10 | `s5::eval::overlaps_protected` | 1.8% |
| tracker-after | Manifold | 1 | `Material::residue_cells count` | 18.2% |
| tracker-after | Manifold | 2 | `s5::plan::field::intersection_parameters` | 7.8% |
| tracker-after | Manifold | 3 | `Vec<f64>::extend_trusted` | 6.5% |
| tracker-after | Manifold | 4 | `<s5::plan::material::Material>::stamp_with` | 5.6% |
| tracker-after | Manifold | 5 | `<s5::plan::material::Material>::occupied` | 5.5% |
| tracker-after | Manifold | 6 | `s5::plan::wavefront::passes::clip::<s5::plan::wavefront::closed::next::{closure#0}::{closure#0}>` | 4.9% |
| tracker-after | Manifold | 7 | `protected edge predicate` | 4.7% |
| tracker-after | Manifold | 8 | `clear_capsule row walk` | 3.5% |
| tracker-after | Manifold | 9 | `<s5::plan::material::Material>::try_sweep::<s5::plan::motion::CutRejection, core::iter::adapters::map::Map<core::ops::range::Ra…` | 3.2% |
| tracker-after | Manifold | 10 | `clear_capsule row predicate` | 2.6% |
| wave-after | Bracket | 1 | `quicksort<usize>` | 28.6% |
| wave-after | Bracket | 2 | `s5::clearance::axial_geometry::covers` | 8.6% |
| wave-after | Bracket | 3 | `small_sort_network<usize>` | 7.3% |
| wave-after | Bracket | 4 | `quicksort<f64>` | 5.6% |
| wave-after | Bracket | 5 | `madvise` | 3.7% |
| wave-after | Bracket | 6 | `<s5::plan::material::Material>::occupied` | 3.4% |
| wave-after | Bracket | 7 | `<alloc::vec::Vec<usize>>::dedup_by::<<alloc::vec::Vec<usize>>::dedup::{closure#0}>` | 3.3% |
| wave-after | Bracket | 8 | `clear_capsule row predicate` | 2.8% |
| wave-after | Bracket | 9 | `protected edge predicate` | 2.4% |
| wave-after | Bracket | 10 | `small_sort_network<f64>` | 2.3% |
| wave-after | Mold | 1 | `<s5::plan::material::Material>::occupied` | 17.9% |
| wave-after | Mold | 2 | `clear_capsule row predicate` | 10.9% |
| wave-after | Mold | 3 | `protected edge predicate` | 10.7% |
| wave-after | Mold | 4 | `clear_capsule row walk` | 8.3% |
| wave-after | Mold | 5 | `quicksort<usize>` | 6.5% |
| wave-after | Mold | 6 | `<s5::plan::field::Polygon>::contains` | 4.7% |
| wave-after | Mold | 7 | `<s5::plan::material::Material>::stamp_with` | 4.0% |
| wave-after | Mold | 8 | `protected edge predicate` | 3.1% |
| wave-after | Mold | 9 | `<s5::plan::field::Polygon>::contains_chord_with_tolerance` | 2.5% |
| wave-after | Mold | 10 | `<s5::plan::material::Material>::clear_capsule` | 2.5% |
| wave-after | Manifold | 1 | `<s5::plan::material::Material>::occupied` | 12.7% |
| wave-after | Manifold | 2 | `quicksort<usize>` | 11.3% |
| wave-after | Manifold | 3 | `s5::plan::field::intersection_parameters` | 9.6% |
| wave-after | Manifold | 4 | `Vec<f64>::extend_trusted` | 7.1% |
| wave-after | Manifold | 5 | `protected edge predicate` | 6.3% |
| wave-after | Manifold | 6 | `<s5::plan::material::Material>::stamp_with` | 5.9% |
| wave-after | Manifold | 7 | `s5::plan::wavefront::passes::clip::<s5::plan::wavefront::closed::next::{closure#1}::{closure#0}>` | 4.9% |
| wave-after | Manifold | 8 | `clear_capsule row predicate` | 3.1% |
| wave-after | Manifold | 9 | `<s5::plan::field::Polygon>::contains` | 2.8% |
| wave-after | Manifold | 10 | `clear_capsule row walk` | 2.8% |

### Largest remaining Box-owned planning functions

CPU is estimated from exclusive samples under the core call tree, scaled to the measured planning CPU. Inlined and unwound symbols and library work can be unattributed. Conversion of sample share to CPU is approximate.

| Tracker sample | Function | Estimated planning CPU s | Owner |
|---|---|---:|---|
| Bracket | `Material::residue_cells count` | 2.666 | Box |
| Bracket | `Material::occupied` | 1.312 | Box |
| Bracket | `Material::stamp_with` | 1.291 | Box |
| Bracket | `Material / field capsule predicates` | 0.677 | Box |
| Bracket | `Polygon::contains` | 0.423 | Box |
| Bracket | `ClearedColumns::clear_arrival` | 0.402 | Box |
| Bracket | `ClearedColumns::point_clear` | 0.360 | Box |
| Bracket | `stepper` | 0.317 | Box |
| Mold | `Material / field capsule predicates` | 4.243 | Box |
| Mold | `Material::occupied` | 3.188 | Box |
| Mold | `Material::stamp_with` | 3.124 | Box |
| Mold | `Material::residue_cells count` | 2.913 | Box |
| Mold | `Field::clears_protected_chord` | 2.808 | Box |
| Mold | `ClearedColumns::clear_arrival` | 1.710 | Box |
| Mold | `Polygon::contains` | 1.224 | Box |
| Mold | `wavefront::poisson` | 0.760 | Box |
| Manifold | `Material::residue_cells count` | 9.473 | Box |
| Manifold | `Material / field capsule predicates` | 4.051 | Box |
| Manifold | `field::intersection_parameters` | 4.030 | Box |
| Manifold | `Field::clears_protected_chord` | 3.101 | Box |
| Manifold | `Material::stamp_with` | 2.933 | Box |
| Manifold | `Material::occupied` | 2.848 | Box |
| Manifold | `ClearedColumns::clear_arrival` | 1.962 | Box |
| Manifold | `Material::try_sweep` | 1.646 | Box |

## Identity and handoff

The only code files changed are `arrival.rs`, new `arrival_stock.rs`, `closed.rs` and `wedge.rs` in `src/plan/wavefront/`. The internal module declaration in `arrival.rs` is the only new module hook.

The clean timing overlay copies Box `081f4bba`, applies Run 48 (`wedge.rs`, `closed_corner.rs`, `closed.rs`), then the four Run 49 files. Git's one-line-context apply check accepted all Run 49 edited hunks. The broader context differed in an unchanged wrap of `check_air` in `arrival.rs`. The earlier Run 45–46 trial overlay failed its apply check in `material.rs` and `wavefront/mod.rs`. Those hooks and the dependent `material_rows.rs` and `material_count.rs` modules remain out of the timing copy. The archived Run 45 tracker parity build uses its saved compatible overlay. The separate timed copy includes the existing Run 47 phase clocks and scratch-only Run 49 counters.

- The focused ordered-prefix memo test passed.
- Changed code has zero fixture-literal or sample-identity matches. The whitespace check passed.
- Run 45 level/configuration and coupon pairs matched 31/31 after removing timing fields. [SHA-256 receipts](/private/tmp/s5-run49/parity.json)
- Run 48 schedule comparisons matched 77/77 after removing timing fields. [SHA-256 receipts](/private/tmp/s5-run49/schedule-parity.json)

On the resolved merge, the Box should run whole chronological parity for Tracker Auto + links and default Wavefront, the full 64-coupon path and decoded-coverage checks, the pinned production camcheck, and independent replay. It should also repeat the planning/posting/replay CPU split on all three samples with one planner and one Rayon thread. Its merged material-count hooks are the next bulk cost to verify. The angular certificate and scalar step costs remain prominent on Mold. Bracket's Wavefront axial-posting investigation should keep call-site counts separate from Tracker timing.

[Observed overlay file list](/private/tmp/s5-run49/overlay-applied.txt) · [Stage CPU](/private/tmp/s5-run49/phase-times.json) · [Raw profiles and receipts](/private/tmp/s5-run49/results) · [Top-ten symbols](/private/tmp/s5-run49/top-ten.csv)
