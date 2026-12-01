# WP-27 brief: scallop (constant-cusp) finishing

Read `cam/design/multiaxis/cam-library-plan.md` sections 3.4, 5.9, 6.2
(Scallop row), 6.4 (tilted finishing) and 8 (rules, WP-27 row), and
`cam/design/multiaxis/spike-s1.md` in full: its recommendation decides the
design and lists the gates and open items this package inherits. Use the
WP-26 strategies as the model for structure, app registration, selection,
axis policies, tests and Lab cases: `crates/chipwise-ops-surface/src/
{parallel,waterline}*`, `crates/chipwise-cam/src/engine/next_surface.rs`,
`crates/chipwise-cam/src/engine/tests/surface.rs`, and
`cam/design/multiaxis/codex-wp26.md` (status and gaps).

## Goal

A scallop finishing strategy in `chipwise-ops-surface` (`src/scallop*`)
whose passes are level sets of a geodesic distance field on the working
surface, spaced for a requested cusp height, registered in the app as the
existing `scallop_finish` operation kind.

## Design (decided by S1)

1. **Working mesh.** Selective conforming subdivision of the region's
   triangles so no edge exceeds about one stepover (S1 open item 2: refine
   only where an edge exceeds the stepover, never blanket subdivision).
   Subdivision does not move the surface. If this belongs in
   `chipwise-geom` as a T1 operation per S1, add it there as a small,
   tested module (new file) and note it.
2. **Field.** Direct fast marching on the triangle mesh with bounded
   obtuse-angle unfolding, from the region boundary (outside-in) or from a
   seed (inside-out), per connected component. Optional isotropic weighted
   metric from the local effective cutter radius (S1: "weighted metric,
   two passes") so the spacing tracks `sqrt(8 h R r / (R + r))` with the
   swept-envelope effective radius under the active axis policy.
3. **Passes.** Extract level sets at the computed spacing as guide curves,
   optionally connected into a single spiral. Locate with the standard
   pipeline (contact, clearance, linker), exactly like waterline guides, so
   any camcore axis policy and projection works.
4. **Pre-solve checks** (S1 open item 4): seed reachability per component,
   non-manifold edges, coverage after extraction. A failure reports a
   machinist-facing reason, or falls back (S1 item 5) to slope-corrected
   constant stepover on a valid chart using the WP-26 parallel or waterline
   machinery, with the fallback recorded in the operation's notes.
5. **Seams** (S1 item 3): use CAD face provenance where the import has it;
   otherwise report unresolved seams rather than silently splitting fronts.

## Generality

Same rule as WP-26: any chart, any camcore axis policy (`Fixed` and
`LeadLean` tested), shared WP-14d Selection (target faces, containment,
slope and height, avoid zones), no machine-specific constants. The public
library API is usable directly by the blade benchmark.

## Acceptance

Standard gates (validate, lower, zero gouge beyond tolerance, zero
collisions, zero rapids through stock, scoped leftover, deterministic
posting) through the app chain, plus:

- Cusp, redefined per S1 item 1: measure inter-pass crests, coverage and
  penetration, not pointwise cusp. On the sphere and on a 45 degree plane,
  crest height within 20% of the request over the fitted area, where
  parallel would differ by about 40%. Coverage of the selected region at
  least 95%.
- Mold: the cavity region from S1 (faces 2, 6-8, 17-22 up to 50 degrees)
  plans, replays clean and covers the region, including face 8's floor.
- Blade: the turbine blade coupon (`crates/chipwise-camcheck/src/coupon/
  blade.rs`, gate tests in `crates/chipwise-gate/tests/plan/blade.rs`) with
  `LeadLean` on a 5-axis test profile. LeadLean on curved surfaces depends
  on WP-14e (`claude/project-thread-3ig0y4-e`), which is not on main yet;
  write these tests now and mark them `#[ignore = "needs WP-14e"]` if they
  fail only for that reason. The dispatcher will rebase when 14e lands.
- Mutations: uniform spacing instead of the cusp-derived spacing fails the
  crest gate on the sphere; skipping refinement fails coverage on mold face
  8.
- Plan-time budget: a timing test for the mold and the sphere with
  wall-clock budgets (mold scallop preview a few seconds; field plus guide
  stages well under 1 s), reported always and enforced only when
  `CHIPWISE_ENFORCE_PLAN_BUDGET=1` (follow the pattern in the contour tests
  on branch `origin/wp21-wear`: `enforce_plan_budget()`). Tell the
  dispatcher the test names so the integration lane's `TIMING_TESTS` list
  can include them.

## Owned paths

`crates/chipwise-ops-surface/src/scallop*` and its tests, the scallop
mapping in `crates/chipwise-cam/src/engine/` (new `next_scallop.rs` or an
addition to `next_surface.rs`) and the registry line, new camcheck coupons
(new files plus a line in `coupon/mod.rs`) and their Lab baselines, an
optional small `chipwise-geom` subdivision module, and this brief. Do not
edit camcore, contact, kinematics, post or sim. If you need something
there, record the gap.

## Process

Work on this branch. Commit in small, focused steps with `robo-git`; do not
push. Run cargo in `nix develop $HOME/src/github.com/gardnervickers/chipwise
-c ...` with `CARGO_BUILD_JOBS=8` and `CARGO_TARGET_DIR=<worktree>/target`.
Do not run workspace-wide `cargo fmt` (it rewrites `cam/vendor`); use
`cargo fmt -p <crate>`. Iterate with focused tests and finish with
`scripts/check.sh --fast` (not the full check). Append a `## Status`
section here: API, test results with numbers, plan times, gaps.
