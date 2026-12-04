# S5 run 58v on NixOS (Mac a5743473 on bbf7a350)

| Claim | Verdict |
|---|---|
| 1. Bracket verdict parity with run 57 at 1 and 4 threads, native NC byte-identical, pinned camcheck and six zeros | PASS |
| 2. Adaptive and pocket byte identity against bbf7a350 | NOT RUN. Stopped during the base capture, at the adaptive thread's request under Gardner's fast-iteration rule. The patched capture had completed. |
| 3. Sim test suites | NOT RUN (stopped, as above) |
| 4. sparse_bins gating: no default path reaches the new code | PASS (review) |

## 1. Bracket prepared audit and pinned camcheck

The native adapter exited 0 with both `RAYON_NUM_THREADS=1` and `RAYON_NUM_THREADS=4`. Both runs and run 57v produced identical prepared stream bytes (SHA-256 `91ff966b5fcd82834e757d976b8d7da85326a142f0ce9e4962280a4cf10f1d7e`). Each audited all 38,644 moves, so the identical ordered legs and all-clear counts establish parity for every verdict. The programs match each other and `/tmp/s5-run57v/live/native.nc` byte for byte (1,722,936 bytes, SHA-256 `303cb742589f4bf2b580d31a1f7253c8febcb641416390436e483bb86d831078`). Native decoding covered 38,644 of 38,644 supplied chords, with zero omitted cuts and entries at both thread counts.

| Level | Audited and clear, 1 thread | Audited and clear, 4 threads | Contacts, each | Unresolved, each | Columns tested, each |
|---|---:|---:|---:|---:|---:|
| L0 | 9,643 | 9,643 | 0 | 0 | 759,528 |
| L1 | 9,470 | 9,470 | 0 | 0 | 2,059,560 |
| L2 | 8,920 | 8,920 | 0 | 0 | 2,226,379 |
| L3 | 3,032 | 3,032 | 0 | 0 | 2,174,287 |
| L4 | 3,018 | 3,018 | 0 | 0 | 2,703,736 |
| L5 | 3,198 | 3,198 | 0 | 0 | 2,901,857 |
| L6 | 1,363 | 1,363 | 0 | 0 | 32,495 |
| **Total** | **38,644** | **38,644** | **0** | **0** | **12,857,842** |

The audit's elapsed wall time was 75.063 s at one thread and 55.313 s at four. Run 57v recorded 2,213.979 s at one thread on NixOS. The Mac report recorded 675.150 s for its one-thread baseline and 28.499 s and 23.105 s for its final one- and four-thread runs. Timings are informational.

The frozen Linux camcheck executable from `4605c8c2` ran once against each new schedule and exited 0 both times. The two omission vectors and the rapid collision counts are zero at each of the seven levels.

| Pinned gate | 1-thread schedule | 4-thread schedule |
|---|---:|---:|
| Omitted cut chords | 0 | 0 |
| Omitted entry chords | 0 | 0 |
| Engaged fed travel | 0 moves, 0 mm | 0 moves, 0 mm |
| Wrong-direction cutting | 0 moves, 0 mm | 0 moves, 0 mm |
| Rapid stock collisions | 0 | 0 |
| Entry violations | 0 | 0 |

## 4. Sparse replay reachability

I reviewed the run 58 patch against `bbf7a350` in simulator `stock.rs`, `stock/planning.rs`, `stock/replay_vec.rs` and `stock/planning/sparse.rs`, and in stockview `commit.rs` and `lib.rs`. I also traced the pattern and pipeline dispatch and searched the candidate crates and the native adapter for every caller. The relevant grep was:

```sh
rg -n 'sparse_bins|sweep_tiles\(|sweep_grid\(|sweep_continuation\(|sparse::|sparse_remaining|replace_sorted\(|after_single_removal\(|sweep_prepared_with_cutting_inset\(|apply_with_replay\(|commit_prepared\(|prepared::finish\(|fn prepared_posted_step' \
  "$app/crates" "$spike/cam/spikes/s5-front/src"
```

`sparse_bins` is an immutable parameter of the private `sweep_tiles`. Both construction sites are literal arguments.

| Site | Argument | Reachability |
|---|---|---|
| Simulator `stock.rs:1412`, `sweep_grid` | `false` | Standalone replay enters via `simulate_input` at `stock.rs:1207`. Dense planning enters from `sweep_continuation` at `stock/planning.rs:304`. |
| Simulator `stock/planning/sparse.rs:100`, `changed_rays` | `true` | `continue_rays` calls `changed_rays` for the three axes. Its only caller is the prepared branch of `sweep_continuation` at `stock/planning.rs:284`. |

The two upstream `prepared` parameters have four literal argument sites.

| Parameter | `false` | `true` |
|---|---|---|
| Stockview `DexelStock::apply_with_replay` | `DexelStock::apply` at `commit.rs:425`. Ordinary concrete and trait commits, and both engagement replay/query entry points, go through `apply`. | `Model for DexelStock::commit_prepared` at `commit.rs:706`. The blanket `StockView for M` forwards the explicit method to `Model`. Both trait defaults delegate to ordinary `commit`. |
| Simulator `sweep_continuation` | `sweep_with_cutting_inset` at `stock/planning.rs:156`. `sweep` delegates here, including new dexel stock from `DexelStock::from_analytic`. | `sweep_prepared_with_cutting_inset` at `stock/planning.rs:177`. Stockview chooses it inside the `prepared` branch at `commit.rs:473`. The sparse-module unit test explicitly calls it too. |

The sole production `.commit_prepared` call is in `chipwise-camcore/src/pipeline/prepared.rs:248`. The two pipeline dispatch paths, `plan_with_fixture_leftovers` and `plan_with_stats`, enter `prepared::finish` only when `Pattern::prepared_posted_step()` returns `Some`. The trait default returns `None`. The only overrides in the searched sources are the spike's `LivePattern` and the camcore prepared test fixture. The audit holds the sparse successor locally, retains only accepted cuts with positive removal, and returns the toolpath. The operation chain uses ordinary stock commits for its own snapshots (`chipwise-cam/src/engine/stock.rs:206`).

The other two calls from outside `sparse.rs` into that module are `Remaining::volume` through `PlanningStock::remaining_mm3` and `Remaining::is_empty` through `PlanningStock::is_empty` (`stock/planning.rs:626–638`). Both require `sparse_remaining = Some`, assigned by the sole `PlanningStock` construction site after `continue_rays` succeeds. Dense construction yields `None` and uses its summary volume. The volume query also serves the stock centroid, and the emptiness query also serves stock fingerprints and meshing. For `DexelStock`, volume, fingerprints, meshing, and the trait emptiness and volume-bounds queries delegate to these planning-stock methods. The sparse unit test explicitly exercises both query methods. `continue_rays` alone calls `ReplayVec::replace_sorted`, the sole constructor of the `Indexed` directory variant. The fast `Ray::after_single_removal` path also requires a sparse continued predecessor and a one-sweep tile. Default callers do execute the shared tile and archive logic, including the common snap and ordering helpers.

The reachability result covers the checked-in call graph starting from ordinary stock or a blank. External callers can explicitly request prepared replay through the public APIs and query the prepared snapshots they create.
