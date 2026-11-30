# Brief: in-process stock between operations

Read `cam/design/multiaxis/cam-library-plan.md` sections 5 (stock view),
7 and 8A, `cam/design/multiaxis/conventions.md`, `crates/chipwise-gate/README.md`
(the two-level clearing slice already plans level two against committed
stock), `crates/chipwise-stockview/src/commit.rs` (`DexelStock::commit`),
`crates/chipwise-cam/src/lib.rs` (`Planner`, `plan_inner`'s per-setup loop),
`crates/chipwise-cam/src/engine.rs` (`run`, `ChainGeometry`) and
`crates/chipwise-cam/src/engine/environment.rs` (`ProgramGeometry`, which
today hands every operation the authored blank). The WP-20 brief
`codex-wp20.md` lists this as an upstream gap.

## Goal

Every operation plans against the stock left by the operations before it,
not the blank. This is a prerequisite for rest machining and adaptive
clearing, so correctness first, then caching so interactive edits stay fast.

## Semantics (state these in module docs and keep them)

- Stock is one part-frame state for the whole job. It carries across setups
  in job program order (setup order, then operation order within a setup),
  because the part frame does not change when the part is refixtured.
- Operation k's incoming stock is the blank committed with the canonical
  toolpaths of every earlier operation that produced a toolpath. Disabled,
  unavailable and refused operations remove nothing.
- Commit with `DexelStock::commit` and the operation's own tool assembly. The
  spacing is derived from the job tolerance and stock size, stated in one
  place, bounded so a large stock cannot exhaust memory (refuse with a clear
  message rather than silently coarsening below tolerance).
- A commit failure (unknown tool, simulator collision) refuses the operation
  that produced the path with a machinist-readable reason, and later
  operations plan against the last good stock. Say so in the outcome.
- The result must be byte-identical with a cold cache and a warm one, and at
  any thread count.

## Caching and invalidation

- Extend `Planner` (it already caches target recognition) with an operation
  cache. Key each operation result by a digest of everything that determines
  it: the operation's resolved inputs (kind, overrides, calculated params,
  target geometry, tool and holder, setup mount, fixtures that apply to it),
  the part digest, the job tolerance, and the incoming stock key.
- The incoming stock key is a chain: key(k) = H(key(k-1), digest of
  operation k-1's toolpath bytes). Using the toolpath digest, not the input
  digest, gives early cutoff: an edit that does not change an earlier path
  does not invalidate later ones.
- Cache the post-commit `DexelStock` alongside each path (it is `Arc` shared
  state, so snapshots are cheap). Bound the cache (entries and approximate
  bytes), evict least recently used, and never let a miss change the result.
- Tests: editing operation k replans k and later only (count planner calls
  with a test registry); an edit that leaves k's path unchanged replans only
  k; reordering, disabling and re-enabling operations invalidate correctly;
  cold vs warm plans are byte-identical; a corrupt or evicted entry is just a
  miss.

## App, simulation and Lab

- `ProgramGeometry` (or its replacement) supplies the incoming stock per
  operation through the existing `chain::plan_and_link` `PlanInput::stock`
  (`&dyn StockView`); `DexelStock` implements `StockView`. Do not edit
  `chipwise-gate` or `chipwise-camcore`.
- The server simulation replays the posted program independently; that stays
  the oracle. Add a test that the planner's committed stock after the last
  operation agrees with the simulator's final stock (removed volume and
  occupancy at sample points within two spacings) on a job with two facing
  operations at different floors, and that the second facing plans one level
  against committed stock instead of the full depth from the blank.
- If the Lab or workbench shows per-operation stock today, make it use the
  same committed states; if not, do not build new UI here, just note it.
- Report the cost: plan time cold and warm for the three samples
  (bracket, manifold, mold) with their default jobs, before and after, and
  the time for a one-operation edit late in the job.

## Optional second part: periodic stock sections for cylinder facing

Only after the above is green and committed. The WP-20 ignored test
`crates/chipwise-ops-prismatic/tests/facing.rs` radial-facing case needs a
chart-level stock section on the cylinder chart: a periodic region that keeps
axial openings and treats the seam as an interior adjacency, plus raster
clipping that understands the period. Add the smallest adapter in
`chipwise-stockview` (section on a `CylinderChart` level) and, if needed, in
the facing strategy, so the same facing code faces a bar down to a smaller
radius. Un-ignore the test and add the standard gates. Chart unification has
landed (`chipwise_geom::ChartGeometry`), so use it. If this needs changes to
camcore's `ParallelLines` or geom2d, keep them minimal and in their own
commit, and stop and report if it grows beyond that.

## Process

Branch from `origin/main`. Commit in reviewable steps (semantics and commit
loop, cache, simulation agreement test, then the optional part). Run all
cargo and check commands inside `nix develop <repo> -c`, with
`CARGO_BUILD_JOBS=8` and your own `CARGO_TARGET_DIR`. Run focused tests and
`scripts/check.sh --fast`; do not run the full suite. Commit with
`robo-git commit` if plain `git commit` cannot sign. Do not push. Finish by
appending a Status section (what passes, timings, cache hit evidence, any
upstream gaps) to this brief and committing it.

## Status

Job planning advances one part-frame stock state across setups in program
order. Each accepted path is swept with its resolved cutter and holder.
A rejected sweep reports the replay failure and tells the operator that
subsequent operations use the last good stock.

Planning requests a pitch of the smaller of `√2 × job tolerance` and
`longest stock side / 128`. The transverse projection distance to a native
ray is at most the job tolerance. Planning refuses grids above 2,048 cells
per axis or 2 million dexel rays. It uses a compact contour when all three
ray grids agree on a retained box. General contours have separate budgets
of 64 million native lattice points and 2 million triangles.

The planner retains up to 24 recent operation results and 384 MiB of
estimated path and replay data. The stock key chains canonical path
digests. A parallel chain tracks the assembly geometry used in each sweep,
since a tool can change its geometry under the same ID. Derived query
views are shared during an operation and released after planning it.

### Verification

- `scripts/check.sh --fast` passed in the requested Nix shell. All three
  fast acceptance coupons passed with zero failing baseline changes.
  The final cache-key change passed the fast checks for its affected crates.
- The test registry recorded three calls on a cold three-operation job and
  zero on its warm repeat. A path-changing edit to operation two called
  operations two and three. A subsequent edit with identical path bytes
  called only operation two.
- Reordering, disabling, re-enabling, corrupt entries and LRU eviction
  preserved the expected paths and plan bytes. Unknown tools and replay
  collisions refused the responsible operation and preserved the preceding
  stock. The oversized-grid case reported the requested tolerance and the
  simulator limit.
- The second facing used one level after the first cut and three levels on
  the blank. The planner and independently decoded LinuxCNC replay each
  removed 1,357.365 mm³ at 0.14141 mm pitch. They agreed at all 18 occupancy
  samples, and the replay passed the standard gates.
- A top cut and bottom cut both persisted in the final part-frame stock
  with an empty setup between them.
- The three default sample plans had identical SHA-256 digests at one and
  four Rayon threads. Each run also compared the full cold and warm bytes.
- The existing bracket, manifold and mold facing tests passed posted replay,
  the standard gates and setup-sheet checks. All three measured zero floor
  error, flatness error, gouge and collisions at 0.25 mm replay pitch.

### Sample timing

Wall time in milliseconds from the `ci` profile with four Rayon threads.
Before (`29ae0ac`) and Round 1 (`656be5f`) are single-run measurements.
Round 2 is the median of three runs after rebasing onto `06708ba`.
All use `Job::default()` and the original facing registry. The Round 2 test
pins that registry because the rebase added parallel and waterline
finishing. The measurements exclude STEP import, posting, independent
verification and server cache I/O.

Cold uses a new planner and warm repeats the same job. Each edit
starts from an independently warmed copy of the baseline and changes the
first or last planned operation's pass angle to 7° in program order.

| Sample | Paths | Measurement | Before | Round 1 | Round 2 |
| --- | ---: | --- | ---: | ---: | ---: |
| Bracket | 1 | Cold | 340.5 | 437.2 | 243.1 |
| | | Warm | 301.4 | 73.0 | 36.6 |
| | | Last-op edit | 318.0 | 881.3 | 182.8 |
| | | First-op edit | 253.9 | 420.0 | 178.1 |
| Manifold | 2 | Cold | 691.2 | 1,036.9 | 605.5 |
| | | Warm | 569.6 | 50.1 | 48.2 |
| | | Last-op edit | 536.4 | 489.4 | 295.5 |
| | | First-op edit | 658.7 | 766.3 | 531.9 |
| Mold | 1 | Cold | 552.9 | 657.2 | 446.5 |
| | | Warm | 230.1 | 32.3 | 45.7 |
| | | Last-op edit | 227.3 | 465.6 | 161.1 |
| | | First-op edit | 246.1 | 410.6 | 159.0 |

Both one-path jobs met the cold and edit targets. All warm medians were
under 100 ms. The harness prints a digest of the canonical plan and
asserts the exact operation IDs replanned for each edit.

```sh
RAYON_NUM_THREADS=4 CARGO_BUILD_JOBS=8 \
  CARGO_TARGET_DIR=/home/gvickers/src/github.com/gardnervickers/chipwise-wt/wp20/target \
  nix develop /home/gvickers/src/github.com/gardnervickers/chipwise -c \
  cargo test --locked -p chipwise-cam --profile ci --lib sample_stock_plan_timings -- --ignored --nocapture
```

A separate four-thread run used the full production registry at `06708ba`
with the same default jobs. The mold attempted four finishing operations
after facing, and those attempts were refused. Both mold edits changed the
facing path and retried those dependents. Other checks shared the host
during part of this run.

| Sample | Paths | Attempts | Cold (ms) | Warm (ms) | Last-op edit (ms) | First-op edit (ms) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | 1 | 1 | 244.8 | 37.1 | 185.8 | 193.5 |
| Manifold | 2 | 2 | 599.8 | 48.2 | 287.1 | 518.7 |
| Mold | 1 | 5 | 38,035.0 | 30.5 | 39,946.4 | 43,404.1 |

Use `production_sample_plan_timings` in the same command to reproduce the
full-registry measurement.

### Upstream gaps

- The Workbench shows authored setup bounds and independent timed stock
  from server replay. The Lab displays standalone case stock. The server
  still needs to transfer replay stock across empty setups and support
  per-operation oracle gates after prior cuts.
- The shared lowering clearance hook uses setup-wide stock. Selecting a
  stock snapshot at each operation boundary requires a per-operation
  clearance hook.
- Stock replay can sweep a mixed-role tool shoulder when it can certify
  clearance from incoming stock. A shoulder that might touch stock still
  needs independent role attribution in the simulator's axial slab model.
- The optional cylinder-facing test remains ignored. Periodic offset and
  raster clipping must preserve axial openings and seam adjacency, and the
  facing strategy needs chart-based level and entry checks plus an indexed
  posted replay case. This exceeds a stock-section adapter.

`origin/main` advanced during the work. The branch starts from `deb312c`,
and `8a80370` on main changes simulator stock rays.

## Round 2 (reviewer follow-up)

Gardner's standing goals: toolpath generation must be extremely fast, and
the app recomputes only operations whose dependencies changed. Round 1 is
correct but made cold plans about twice as slow (bracket 569 to 1,049 ms)
and an edit of the last operation costs a full commit. Do these, in order,
as separate commits:

1. **Rebase** onto current `origin/main` (`robo-git rebase origin/main`).
   `8a80370` changed simulator stock rays and `5ed4212` made enabled
   operations without a strategy block export; resolve conflicts, keep both.
2. **Lazy commits.** Commit operation k's path into stock only when a later
   enabled operation with a registered planner actually asks for its
   incoming stock (or a caller asks for the final stock). Cache the commit
   with the same chained key. A job whose last planned operation is edited
   must not commit anything. Target: cold and edit times for the samples
   within 10 percent of the round 1 "before" columns when only one path is
   planned, and warm under 100 ms.
3. **Profile the commit** on the manifold (two paths). Report where the time
   goes (lowering, sweep, contour/boundary rebuild) and take the obvious wins
   that do not change results: for example skipping the boundary rebuild
   until a query needs it, reusing a parent's untouched ray columns, or a
   coarser pitch where the consumer's tolerance allows it (state the bound).
   Results must stay byte-identical with what they are now unless you
   justify a change in the commit message.
4. **Fingerprint.** If camcore on main has a stable `OpInput` fingerprint
   helper (WP-14d), key operation inputs with it. If not, keep your digest
   and leave a one-line TODO naming WP-14d.
5. **Persistent cache, if cheap.** Store canonical paths (not stock) per
   operation key in the server workspace so a restart replans nothing whose
   key is unchanged; stock commits are rebuilt lazily. Corrupt or missing
   files are misses. Skip with a note if this needs more than a small,
   well-tested module.
6. **Freshness in the UI.** Add to each operation outcome whether it was
   reused or planned this time and its plan time in ms. In the workbench
   operation list, show a small, unobtrusive marker for operations that were
   replanned in the latest plan (and the time on hover); keep the change at
   the existing extension points and in the style of the list. Add a browser
   test using the mock server if the workbench has that pattern.
7. Rerun the sample timing test and replace the Status timing table with
   before/round 1/round 2 columns, plus cold, warm, last-op edit and
   first-op edit (which must replan everything downstream whose stock
   changed).

Same rules as above: focused tests and `check.sh --fast` only, commit with
`robo-git commit`, do not push, append a "Round 2 status" section and commit.

## Round 2 status

Rebased onto `06708ba`. That tip includes the ray archive change
(`8a80370`), export blocking for enabled operations without a strategy
(`5ed4212`), and WP-26’s finishing and clearance changes.

A preview settles a pending path when an enabled, registered operation
with a resolved target needs its incoming stock for planning or cache
lookup. Standalone posting and callers requesting final stock use
`Planner::plan_with_final_stock` to settle the last path too. Failed
sweeps refuse their producers and retain the preceding stock. A retained
prefix lets an edit to the last eligible operation skip job-level sweeps.
The linker can still replay batches inside that operation. The dispatch
cache resolves incoming stock before strategy-specific input checks, so an
early refusal at that stage can incur the prefix sweep.

Canonical results and committed snapshots have separate in-memory LRU
limits of 24 entries each, with 32 MiB for paths and 352 MiB for replays
in estimated bytes. The server also keeps up to 256 canonical path entries
and 256 MiB on disk per workspace, scoped to the planner build. Missing
or corrupt entries fall back to planning. The manifold restart test
loaded both paths without regenerating either. Truncating one entry
regenerated just that path and produced identical canonical bytes.

Operation outcomes report whether the result was freshly planned or
reused, with elapsed planning time in milliseconds. The Workbench marks
fresh attempts and shows the time on hover. The timing metadata is
excluded from the canonical plan bytes. WP-14d's stable `OpInput`
fingerprint was absent from main, so the resolved-input digest remains
in use with a TODO.

### Manifold replay profile

Four-thread wall time in milliseconds on the two-path default workload.
These are paired instrumented runs on the first rebase. Set
`CHIPWISE_CAM_TIMINGS=1` when running the timing test to log these stages.

| Stage | Before ray sharing | After ray sharing |
| --- | ---: | ---: |
| Blank initialization | 75.17 | 23.00 |
| Canonical lowering of the first path | 0.018 | 0.015 |
| First path's inter-operation sweep | 78.18 | 56.64 |
| Boundary mesh on the next query | 14.59 | 12.94 |
| Linker batch sweep during the last-operation edit | 62.66 | 44.65 |

Most of the replay cost was blank initialization and sweeping. Untouched
rays share their archived intervals, and the sweep allocates mutable
intervals only when a ray is cut. Boundary meshing still happens on query.
Replay uses the smaller of `√2 × job tolerance` and `longest stock side / 128`.

### Verification

- `scripts/check.sh --fast` passed in the requested Nix shell. It ran
  396 Rust tests and all six fast CAM acceptance cases. The baseline diff
  reported zero failing changes.
- The two-facing stock test agreed with independently decoded posted
  replay. The three posted-facing sample tests passed their gates with
  zero floor error, flatness error, gouge and collisions.
- Cold and warm canonical plan bytes matched for every sample. All three
  SHA-256 digests matched at one and four Rayon threads and matched the
  first rebase's sample digests from before lazy replay and ray sharing.
- The manifold's last-operation edit invoked only that operation's
  planner. A first-operation edit changed its path and invoked both
  planners. The counting registry also confirmed early cutoff for an
  edited input that produced identical path bytes.
- The native API revision test verified that a display-only edit reports
  reuse. The mock-server Playwright test verified that only the freshly
  planned row carries the timed marker after a cutting edit.
