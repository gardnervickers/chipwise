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
