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
