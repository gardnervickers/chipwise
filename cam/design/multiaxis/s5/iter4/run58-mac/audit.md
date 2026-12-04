# S5 run 58 — sparse chronological dexel replay

The production base is `dd898251`. The four-thread profiling build used temporary counters and the same prepared Bracket stream as Run 57, byte for byte. The one-thread baseline comes from Run 57's process CPU measurement and audit wall clock. The optimization applies to the private stock continuation inside prepared audit.

## Baseline profile

The instrumented four-thread audit took **628.029 s wall / 689.466 s CPU**. The dense replay examined every one of the **801,899** dexel rays on every move, for **30,988,584,956** ray visits across **38,644** moves. The same dense grid repeats on each consecutive commit. Cutter contact queried **12,857,842** candidate columns across **1,082** travel moves, with mean **11,883** and median **7,724** per travel move, maximum **138,336**, and mean **333** over all moves.

| Grid | Cutter candidates | Empty first | Live bounds exclude | Miss swept shape | First interval tests, all air | Repeat on preceding move | Cutter grid wall s | Dense replay grid wall s |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| X | 4,341,298 | 739,174 | 2,999,260 | 42,462 | 560,402 | 2,183,160 | 0.0128 | 28.876 |
| Y | 5,247,780 | 3,454,147 | 1,333,588 | 42,845 | 417,200 | 3,538,085 | 0.0165 | 33.252 |
| Z | 3,268,764 | 0 | 1,627,615 | 516,043 | 1,125,106 | 1,353,172 | 0.0268 | 47.143 |
| **Total** | **12,857,842** | **4,193,321** | **5,960,463** | **601,350** | **2,102,708** | **7,074,417** | **0.0561** | **109.271** |

The bounds or cutter shape excluded **83.65%** of candidate columns before their first live-interval query. All **2,102,708** first interval queries found air. The preceding-move repeat is the overlap of candidate grid rectangles for immediately adjacent moves with cutter queries. The overlap rises to **7,693,393** candidates if intervening cutting moves are allowed. Repeats do not establish unchanged stock. Per-grid replay wall sums can overlap because workers run together.

| Audit phase | Wall seconds | Detail |
|---|---:|---|
| Chronological stock replay and commit | 618.491 | 98.5% of audit wall |
| Within replay, full-ray volume/collision fold | 504.741 | Includes reading archived intervals on untouched rays |
| Within replay, rebuilding and sharing ray archives | 57.406 | Page construction and reference-count work |
| Fixed scene, machine and part-gouge sweeps | 5.873 | Existing safety checks |
| Local shank and holder clearance | 0.023 | Analytic and native local checks |
| Exact travel cutter-column calls | 0.077 | Includes per-move setup and profiling output |
| Remaining audit overhead | 3.565 | Loop, deallocation and instrumentation |

[Baseline profile counters](/private/tmp/s5-run58/before-4/profile.json) · [Baseline CPU receipt](/private/tmp/s5-run58/before-4/performance.json)

## Implementation and proof

`StockView::commit_prepared` selects sparse continuation on native dexel stock. The regular replay uses its existing dense result. Both paths call the same sweep binning and ray intersection solver. For a prepared replay, the old solver receives all tiles with any intersecting sweep bound, including tiles containing only one relevant native ray. A bin outside all those conservative bounds has the exact predecessor intervals. A touched bin reads the original rays directly and constructs archive replacements only for rays that change.

The prepared snapshot groups the existing 64-ray pages in directories of 64 pages. The sparse commit shares every directory group, page, and ray outside its changed indices. It uses no geometry approximation, occupancy pyramid, stock-version heuristic, or cross-move verdict cache. Within an active bin the original interval and provenance rules still apply. Per-move removal and collision records fold the changed rays in the original axis/row/column order. An untouched ray cannot contain a new sweep index and hence contributes no newly removed volume or collision. The total remaining volume, when queried, uses the original ordered sum. The routine updates its exact live-ray count only for changed rays and uses that count for the empty-stock decision.

All three axis workers read the same immutable predecessor. The audit still certifies and commits each move against its exact chronological predecessor and publishes only accepted cuts. The exact cutter-column test takes the same caller-supplied posting tolerance, visits the same grids and retains its witness order. Provisional travel replay checks the original non-cutting tool components and does not stamp travel. The audit runs the existing shank, holder, fixture and gouge checks. The only structural addition is a directory group spanning 64 existing ray pages.

The new thin-column regression cuts the prefix of a stock ribbon narrower than a native pitch. The folded stock must retain the live rays beyond that cut even within a touched coarse bin. A fed continuation into them is refused. A separate test compares the full contact diagnostic and audit counters at one and four Rayon threads. The simulator regression compares dense and sparse archived intervals, removal and remaining volumes bit for bit, and collision records in order across sequential cuts and rapids.

A stack sample of the first sparse version showed allocation and sorting while rebuilding changed-ray archives. For a tile with exactly one sweep, the final version splices the removed range into the old sorted intervals and preserves their first-removal sources. It shares the existing `1e-9 mm` interval snap with the general sweep. Transferred zero-length slots use the general stable archive sort. Two additional interval slots in the allocation are enough for the two boundary fragments. Multi-sweep tiles use the existing general solver. [First sparse build stack sample](/private/tmp/s5-run58/optimized-sample.txt)

## Timing and verdict parity

| Build and Rayon threads | Audit CPU s | Audit wall s | Native plan wall s | Audit share |
|---|---:|---:|---:|---:|
| Run 57 baseline, 1 | 674.656–675.150 | 675.150 | 700.766 | 96.3% |
| Baseline, 4 | 689.466 | 628.029 | 653.369 | 96.1% |
| Final, 1 | 28.455 | 28.499 | 54.395 | 52.4% |
| Final, 4 | 31.501 | 23.105 | 48.820 | 47.3% |

The final audit used roughly **24× less CPU** at one thread and **22× less CPU** at four. The audit share target of 10% remains unmet. Final dexel sweep time is **21.972 s** at one thread and **16.648 s** at four, the largest stage remaining. The four-thread plan spent **25.715 s** outside the audit, corresponding to an audit budget of **2.857 s** for the requested share. CPU comes from process counters at the audit boundaries and includes CPU on all active threads. Phase timing output was enabled for the fresh runs. [One-thread baseline CPU](/private/tmp/s5-run57/audit-cpu.json) · [Final one-thread CPU](/private/tmp/s5-run58/after-1/performance.json) · [Final four-thread CPU](/private/tmp/s5-run58/after-4/performance.json)

Every source leg matches Run 57 byte for byte. There are **38,644 clear verdicts, zero contacts, zero unresolved moves and zero verdict differences** at either thread count. The original audit receipt reports counts per level. Equal audited and clear counts with no refusal determine each individual verdict over the identical source stream. The native NC SHA-256 is `303cb742589f4bf2b580d31a1f7253c8febcb641416390436e483bb86d831078` on Run 57, the rebased baseline and both optimized runs. [Per-move verdict comparison](/private/tmp/s5-run58/verdict-parity.tsv) · [Per-level receipt](/private/tmp/s5-run58/verdict-parity.json)

## Bracket native gates

Native lowering and posting succeeded with the prepared feature enabled. Decoded coverage is **38,644/38,644** motion chords. Pinned production camcheck exited **0**. The replay trace matched all native XYZ endpoints and rapid/feed modes. The pinned test format used the cut feed for 111 fed axial arrivals. Native NC preserves their entry feed and measures **179.744 s** non-cutting against the kernel's **622.617 s**. [Native coverage](/private/tmp/s5-run58/after-1/native-coverage.json) · [Pinned camcheck](/private/tmp/s5-run58/gates/pinned-camcheck.json) · [Posted sequence comparison](/private/tmp/s5-run58/gates/replay-equivalence.json)

| Zero gate | Result |
|---|---:|
| Omitted cut chords | 0 |
| Omitted entry chords | 0 |
| Engaged fed travel | 0 moves, 0 mm |
| Wrong-direction cutting | 0 mm |
| Rapid stock collisions | 0 |
| Entry violations | 0 |

The strict decoded audit passed at the shared **0.0001 mm** tolerance. On **640** floor-fed chords it found zero removal witnesses, zero centre excursions beyond tolerance, and zero protected-radius deficits beyond tolerance. The maximum centre excursion was **0.000045244 mm** and the maximum protected-radius deficit was **0.000021607 mm**. Both spike Cargo files were restored byte for byte. This report is the only spike change. [Strict geometry receipt](/private/tmp/s5-run58/gates/strict-results/summary.json)

## Focused verification and default byte identity

All builds and runs were serial under `nice -n 15` and `caffeinate -i`. Cargo used `-j 4` and `RUST_TEST_THREADS=4`. The golden capture and focused suites used one Rayon thread. The prepared test exercised pools of one and four threads. Cargo test rows used `nix develop -c cargo test --offline --locked --release -j 4` with the arguments below.

| Arguments or command | Result |
|---|---:|
| `-p chipwise-sim --lib stock::planning::sparse::` | 1 passed |
| `-p chipwise-camcore --lib link::` | 33 passed |
| `-p chipwise-camcore --test link_entries --test link_clearance --test link_audit --test pipeline_review_link` | 48 passed, 1 timing test ignored, including all 9 prepared regressions |
| `-p chipwise-cam --lib engine::roughing::` | 13 passed, 8 ignored including the temporary capture helper |
| `-p chipwise-cam --lib engine::roughing::tests::run53_default_bytes -- --ignored --exact --nocapture` | 1 passed on each of base and candidate, 18 artifacts identical |
| `-p chipwise-gcode --test fixtures` | 2 passed |
| `-p chipwise-cam --test operation_catalog --test operation_kind_literals` | 3 passed |
| `nix develop -c python scripts/generate-rust-feeds-fixtures.py --check` | Exit 0, 311 cases |

Plan JSON, canonical toolpath JSON and posted NC for adaptive and pocket on Bracket, Manifold and Mold are **18/18 byte-identical** against `dd898251`. The capture helper was restored. Fixture-literal grep found **zero matches** in added production and test lines. The production diff is **9 files, +940/−229**, counting the new sparse replay module. Production changes are uncommitted. [Focused commands](/private/tmp/s5-run58/focused.sh) · [Base capture](/private/tmp/s5-run58/base.sh) · [SHA-256 receipt](/private/tmp/s5-run58/parity.json) · [Fixture-literal grep](/private/tmp/s5-run58/literal-grep.txt)
