# WP-26 brief: parallel finishing, and waterline with flat detection

Read `cam/design/multiaxis/cam-library-plan.md` sections 3.4, 3.5, 5.9,
6.2 (Parallel and Waterline rows), 6.4 (Tilted multi-axis finishing), 8
(rules for every package, the WP-26 row) and 8A.3 to 8A.6, and
`cam/design/multiaxis/conventions.md`. Read `crates/chipwise-gate/README.md`
and its `tests/strategy/{contour,clearing}.rs`: they are the current example
of a strategy-shaped client of the framework, the linker, lowering, post and
the simulator oracles. This brief narrows the plan.

## Goal

Two finishing strategies in `chipwise-ops-surface`, built in their
generalized form from the start, registered in the app so they can be
planned with the `next` engine:

1. **Parallel.** Lines on a chart at a stated angle and stepover, sampled
   adaptively and placed against the part by the contact engine (WP-10),
   with optional slope limits (only cut where the surface slope is inside a
   range), climb/conventional or both-directions (zigzag) control, and links
   by the standard linker (WP-15).
2. **Waterline.** Closed loops at levels along the tool axis from the
   contact engine's level loops (WP-11, `chipwise-contact/src/level*`), with
   optional level refinement where the slope is shallow (bounded scallop
   between adjacent levels), and **flat detection**: find part regions whose
   normal is parallel to the level direction (within a tolerance, from the
   mesh and analytic plane hints where available) and insert a level at each
   exact flat height, so flats are finished at their true height rather than
   between levels. Order by region and depth, link through the standard
   linker (ramp or helix between levels where the linker offers it).

## Generality rule (hard requirement)

Neither strategy may assume Z-up, three axes, or a particular chart:

- The pattern is generated in a chart supplied by the caller (`PlaneChart`
  at any orientation is the T1 case; the code must take the chart through
  the framework trait, not construct a world-XY plane internally). Waterline
  levels are along the chart/tool reference direction, not world Z.
- The axis policy is a parameter. At minimum `Fixed(u)` for any `u` and
  `LeadLean { lead, lean }` must work and be tested; any other camcore
  `AxisPolicy` must be accepted without strategy changes. With a non-fixed
  policy the contact is re-solved per pose through the standard pipeline
  (stage 3 to 5), exactly as camcore's `pipeline::plan` does.
- No machine-specific constants. Machines only appear in tests, using the
  existing generic test profiles.
- This package will be used directly by a blade benchmark for tilted
  finishing (LeadLean on a 5-axis profile), so the library API (not only the
  app adapter) must be public, documented and usable from another crate.

## Owned paths

- `crates/chipwise-ops-surface/src/{parallel,waterline}*` and the crate's
  `lib.rs`, `Cargo.toml`, tests and benches.
- New coupons in `crates/chipwise-camcheck/src/coupon/` if needed (cone,
  stepped block with exact flats, a dome or sphere), added as new files plus
  a line in `coupon/mod.rs`.
- The registration lines in `crates/chipwise-cam/src/engine.rs`
  `NextRegistry::production()` and a small adapter module in
  `crates/chipwise-cam/src/` (e.g. `next_surface.rs`) that maps the existing
  `parallel_finish` and `waterline_finish` operation JSON (stepover, angle,
  stock-to-leave, tolerance, slope range, bottom Z, tool) onto the library.
  The app job has no axis-policy field yet (WP-50); the adapter uses
  `Fixed(setup tool axis)` until that lands.
- Lab cases for the new coupons if the Lab picks cases up from camcheck.
- This brief, and a status section appended to it at the end.

Do not edit `crates/chipwise-camcore`, `crates/chipwise-contact`,
`crates/chipwise-kinematics`, `crates/chipwise-post`, `crates/chipwise-sim`,
`crates/chipwise-stockview` or the gate crates. WP-14c (arcs, curve passes,
projection modes) and WP-14d (Selection: target faces, containment, avoid
zones, slope/height) are being built in camcore right now, and chart
unification is in flight. Build against today's APIs. If you need something
from those crates, write a small local helper inside ops-surface with a
`// TODO(WP-14d)` note, or stop and record the gap in the status section.
Do not add stock, contact, linking or post code to the strategy crate.

## Acceptance (oracle gates)

Standard gates (plan section 6): toolpath validates, lowering succeeds on the
named machines, zero gouge beyond tolerance, zero collisions, zero rapids
through stock, leftover on the target region within tolerance plus two
spacings, deterministic output (byte-identical post on a repeat run). Use the
gate crate's `chain` (`plan_and_link`, `lower_and_post`, `decode_posted`) and
camcheck oracles, the way `chipwise-gate/tests/strategy/*.rs` does.

Parallel:

- Sphere coupon, ball cutter: measured cusp height on the near-flat top
  matches `r - sqrt(r^2 - (s/2)^2)` within one spacing.
- Zero gouge with flat, ball and bull cutters.
- Slope limit: with a 0 to 30 degree range on the sphere, no cutting move
  lands where the surface slope exceeds the range (plus tolerance).
- Runs at Z-up (`xyz`), at a tilted fixed axis, and with `LeadLean` on at
  least one 5-axis test profile; with `Fixed` along the setup axis the
  output equals the Z-up output transformed into the part frame.

Waterline:

- Cone coupon: loops are circles of the analytic radius for ball and flat
  cutters, within tolerance.
- Stepped block (flats at heights not on the level grid): a pass exists at
  each exact flat height, and leftover on each flat is within tolerance.
- Refinement: with shallow-slope refinement on, the maximum scallop between
  adjacent levels on the sphere is within the request.
- Loops are closed and nested; ordering is by region then depth.
- Runs at Z-up, a tilted fixed axis (levels follow the tilted axis), and
  with `LeadLean` on a 5-axis profile.

Mutations that must fail (add them to the camcheck mutation runner or as
explicit negative tests): parallel without cutter offset (raw surface
points) gouges; waterline with flats disabled leaves stock on a flat;
waterline with levels along world Z under a tilted setup fails the tilted
case.

App wiring (main changed on 2026-11-30, commit 34258e7): camlib planning is
deleted and `NextRegistry` is the only planner. A `NextPlanner` builds a
camcore `OpInput` and submits it to the `PlanChain` the app passes in; the
app plans via `chipwise_gate::chain::plan_and_link`, then lowers and posts in
`crates/chipwise-cam/src/chain.rs`. Model the registration on the existing
end-to-end stand-in strategy test (`impl NextPlanner` in
`crates/chipwise-cam/src/engine/tests.rs`, on the bracket sample). Do not
edit `chain.rs` or the trait.

App: `parallel_finish` and `waterline_finish` appear in
`GET /api/next/kinds`, and planning one of the sample jobs' finishing
operations with `next` returns a validated toolpath (add a test in
`chipwise-cam`'s engine tests or the server's next tests).

Performance: record plan time for each coupon in the status section. Use
batch contact queries and BVHs; no per-sample linear scans of the mesh.

## Process

- Work on the current branch in this worktree. Commit in small, reviewable
  steps with clear messages. Do not push; the dispatcher reviews and pushes.
- Run `scripts/check.sh --fast` and the focused crate tests while iterating
  (`CARGO_BUILD_JOBS=8`, use this worktree's own target dir). Run full
  `scripts/check.sh` once at the end.
- Append a `## Status` section to this file: what was built, the public API,
  test results with numbers, plan times, gaps and TODOs against WP-14c/14d.

## Status

### Public API

- `chipwise_ops_surface::parallel::ParallelFinish` implements camcore
  `Pattern`. It uses the caller's chart and region or chart domain, with
  stepover measured in the chart metric. Set the angle and optional
  `SlopeRange` in radians and choose climb, conventional or zigzag. The
  operation depth is the contact search floor. Use as-given linker ordering
  to preserve raster travel.
- `chipwise_ops_surface::waterline::Waterline` implements `Pattern`. It
  builds WP-11 level loops along the chart reference normal, inserts exact
  flat heights, and rasters the reachable flats. Set a bottom depth in
  `OpInput`, a stepdown on the pattern, and `OrderingMode::ByRegion` on the
  linker. Optional shallow-slope refinement accepts a scallop height.
  `Waterline::fixed(axis, feed)` preserves WP-11 cutter locations for a
  matching fixed axis. `Waterline` itself emits contact guides so any camcore
  axis policy can relocate the cutter through the standard pipeline.
- The production `NextRegistry` exposes `parallel_finish` and
  `waterline_finish` through `GET /api/next/kinds`. The adapter maps the
  existing finish parameters and uses the setup's fixed tool axis and the
  job's finish tolerance. The generated mold waterline operation with a
  setup-local floor of −1.25 mm returned a nonempty, validated path.

### Verification

- `scripts/check.sh --fast` and the full `scripts/check.sh` passed with
  the specified Nix shell, eight Cargo build jobs and the worktree target
  directory. Each passed 933 enabled Rust tests and 2,072 Python tests.
  The full check also passed 170 Fusion dashboard tests and verified the
  Python source and wheel distributions. Pinned vendor verification used
  two ignored links under `cam/vendor/` to the main checkout's copies.
- All five camcheck cases passed in both tiers, with zero failing baseline
  changes.

- The focused app strategy suite passed **11/11**. The replay cases exercised
  canonical validation, lowering, TCP posting, independent posted replay,
  and byte-identical posting on repeated plans. They passed gouge, collision,
  stock-rapid and scoped-leftover gates.
- Parallel on the sphere dome passed for ball, flat and bull cutters. The
  ball cusp differed from the flat-ball prediction by 0.017791 mm at
  0.045 mm spacing, with 100% probe coverage. The 0–30° slope case stayed
  within the 1° test margin. The mounted fixed-axis path matched the
  transformed Z-up cutting geometry within 0.045 mm.
- Waterline cone loops closed and nested top-down. Maximum analytic radius
  error was 0.000636 mm for flat and tilted-flat and 0.000570 mm for ball.
  The disconnected-cone case checked region-first ordering and descending
  depth. The stepped block cut at exactly 0.23 and 0.77 mm and measured
  0.000 mm leftover on both flats. The refined dome measured a 0.015216 mm
  maximum scallop against a 0.041 mm request.
- Both patterns passed `LeadLean` on `xyzbc-head-head` using planar cuts,
  with 12° lead, 9° lean, two feed-dependent axes and the expected relocated
  ball tip. Both measured zero gouge and 0.1175 mm maximum scoped leftover
  against a 0.135 mm gate.
- Raw surface points gouged by 0.08021 mm. Disabling flat detection failed
  the ledge height replay gate. A world-Z level reference under the tilted
  setup failed the reference-axis check.
- The cone and stepped block are registered in the Lab with reference paths
  and both metrics baselines. Each passed both case mutations in both tiers.
  The strategy tests exercise the planned paths through the app's shared
  chain.

### Plan times

Wall time for `plan_and_link` during the focused gate run on Linux.

| Coupon | Operation | Seconds |
| --- | --- | ---: |
| Dome | Parallel, ball | 0.246 |
| Dome | Waterline, refined ball | 0.629 |
| Cone frustum | Waterline, flat | 0.301 |
| Stepped block | Waterline with flats | 0.164 |
| Disconnected cones | Waterline, region ordering | 1.741 |
| Planar coupon | Parallel, LeadLean | 0.139 |
| Planar coupon | Waterline flat cleanup, LeadLean | 0.178 |

### Gaps

- WP-14c needs a checked level projection and tolerance carrier for WP-11
  locations. The fixed-axis form uses explicit poses that the framework
  checks for reachability and clearance. The general form re-locates
  guides under the caller's policy. Faceted dome trials with LeadLean hit
  the framework's four-iteration contact convergence and orientation
  interpolation limits.
- WP-14d needs post-contact slope and selection clipping. Parallel and
  waterline use sampled reference-axis slope selection. A policy that
  changes the axis can change the final witness. App face and containment
  selections currently return a scoped refusal.
- Parallel uses the framework's uniform-metric raster. Waterline takes one
  reference direction from the chart. Its analytic sphere/ball refinement
  uses a meridional cusp bound. Other surfaces use a local planar estimate.
- The default full-depth mold parallel operation took 138.37 s before the
  linker refused entry from the initial blank at approximately
  `[-2.995, -18.360, 25.000]` mm. The app plans each operation against the
  initial blank, so the sample test exercises the accessible shallow band.
  App axis-policy authoring remains with WP-50.
- `origin/main` advanced to `7d0ade9` during verification and now carries
  WP-14c's `ChartPath` and contact projection fields. These results are for
  `wp26` based on `34258e7`. Landing on the newer main requires migrating
  the pass constructors and `OpInput` to that API.
