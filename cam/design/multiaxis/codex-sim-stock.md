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

## Status

- The simulator accepts closed tessellations and borrows final material from
  replay and planning snapshots. The existing analytic blank and transfer
  entry points remain available.
- The focused simulator, stockview and cusp tests passed. The requested
  Nix `scripts/check.sh --fast` passed with zero stable acceptance changes.
  The explicit 100 mm cube at 0.05 mm replayed a 1 mm plunge using
  535,052 KiB peak RSS and 1.70 s wall time,
  including the test launcher. Its native lattice has 8 billion cell centres.
- The dense and run-encoded unit replay produced identical regions, scoped
  metrics, native contour and playback bytes with one and four Rayon threads.
  On the pocket-box and helical-groove Fast coupons at 0.18 mm, an isolated
  build forced packed storage at every pitch. Its Lab reports and `volume.bin`
  files matched the legacy dense build byte for byte with one and four threads.
- All six Fast acceptance reports passed with identical stable fields. Two
  local CI-profile runs with eight Rayon threads used 348.45 → 149.61 s wall
  time and 3,295,172 → 3,193,236 KiB peak RSS. The machine was concurrently
  building and running other checks, so these timings are advisory.
- Blade Full passed at 0.08 mm, including both mutations and the 90° rigid
  replay. The baseline moved from 0.10 to 0.08 mm. Gouge stayed at zero,
  maximum leftover moved from 0.148392 to 0.149595 mm, and removed volume
  moved from 28,566.752340 to 28,566.711266 mm³. The finer lattice changed
  region counts and the crest samples recorded in the baseline. The cusp
  oracle skips clipped blank edges that lack a measurable inward probe.
  The penetration limit stayed at −0.10 mm.
- The two local Blade Full runs used eight Rayon threads in the CI profile.
  From 0.10 to 0.08 mm, wall time moved from 1,606.67 to 590.46 s, reference
  simulation time from 198.02 to 132.01 s, and peak RSS from 19,331,684 to
  13,486,556 KiB (18.44 to 12.86 GiB). Wall time includes the two mutations
  and the rotated replay. System load varied, so timings are advisory.
- Replay storage is based on the three ray grids and cut histories. Exact
  classification against a target, historical metrics and region fingerprints
  still visit voxel centres. Fine stock without a target skips that native
  classification pass. Blade pitches below 0.08 mm remain unmeasured.
  Remounts support signed axis permutations and translations. The optional
  WP-30 profiling test lives off this branch.

| Fast coupon | Before / after elapsed (s) | Before / after reference simulation (s) |
| --- | ---: | ---: |
| Cone frustum | 0.077 / 0.035 | 0.004 / 0.016 |
| Helical groove | 18.901 / 12.638 | 0.450 / 0.394 |
| Pocket box | 14.475 / 7.252 | 0.089 / 0.098 |
| Sphere cap | 7.587 / 5.275 | 0.470 / 0.077 |
| Stepped block | 0.035 / 0.004 | 0.017 / 0.001 |
| Turbine blade | 306.640 / 122.892 | 29.765 / 21.153 |
