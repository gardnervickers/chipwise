# Brief: simulator stock from meshes and in-process state, at fine pitch

Context: the 5-axis blade benchmark (`crates/chipwise-camcheck/src/coupon/blade.rs`)
cannot run its Full tier at the 0.08 mm default because the simulator's
dense grid (`crates/chipwise-sim/src/stock.rs`, `MAX_VOXELS` = 64 M, at most
2048 cells per axis) would need 73 M voxels, so the case uses 0.10 mm. The
simulator's initial stock is also only `StockShape::Box` or `Cylinder`.
Read `crates/chipwise-sim` (stock, planning dexels in `stock/planning*`,
sweep, metrics, query), its README if present, how camcheck and the app
(`chipwise-cam` replay, server simulation) build stock, and plan sections 5.8
(stock view) and 7 (oracle). This brief narrows them.

## Goals

1. **Arbitrary initial stock.** Add stock from a closed triangle mesh
   (`StockShape::Mesh` or a separate constructor taking a `TriMesh`; inside
   by winding number or ray parity, robust to the usual STEP tessellation)
   and from an existing in-process stock state (the snapshot the app and
   stockview already pass between operations: continue from it rather than
   from a blank). Box and cylinder stay as they are, byte for byte.
2. **Fine grids.** Make 0.08 mm and finer feasible for the blade (and a
   typical 100 mm part at 0.05 mm) without a dense 3D array: for example a
   sparse block grid (allocate 8^3 or 16^3 bricks only where the stock
   surface or cutting passes; store full and empty bricks as flags), or tiled
   dexels, whichever fits the existing sweep and metric code best. Keep
   memory bounded with a clear error that names the needed budget. The
   result (removal, leftover, gouge, the volume texture the Lab and workbench
   render) must match the dense grid where both fit: test that on existing
   coupons at a pitch both can run.
3. **Blade Full at 0.08 mm.** Remove the 0.10 mm override in `blade.rs`,
   run the Full tier at the 0.08 mm default and record the baseline; report
   memory and time before and after.
4. **Performance.** No regression on existing fast-tier coupons (report the
   acceptance timing diff). Fine pitch should scale with surface area, not
   volume.
5. **Optional, if quick:** the WP-30 four-flat coupon
   (`crates/chipwise-cam/tests/indexed.rs`) had operations up to 338 ms;
   profile one and fix if the cost is in the simulator or stock commit.

## Constraints

Keep the public simulator API source-compatible where you can; if not,
update all callers (camcheck, chipwise-cam, server). Deterministic bytes
across thread counts. Do not edit camcore pipeline code (other threads).
Wall-clock budgets in tests are report-only unless
`CHIPWISE_ENFORCE_PLAN_BUDGET=1`.

## Process

Branch `simlab` in this worktree. Commit with `robo-git commit` in steps.
Focused tests plus `nix develop /home/gvickers/src/github.com/gardnervickers/chipwise -c
scripts/check.sh --fast` with `CARGO_BUILD_JOBS=8` and
`CARGO_TARGET_DIR=$PWD/target`. Do not run the full suite; do not push.
Finish with a `## Status` section in this brief: what passes, memory and time
numbers, equivalence evidence, open gaps.
