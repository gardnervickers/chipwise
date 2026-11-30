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

### Implementation

- Pass 2 integrated WP-14c at `7d0ade9` and then rebased onto
  `origin/main` at `2981053` when the shared-chart changes landed.
  Final verification uses `2981053`. Main advanced to `deb312c` with
  WP-20 facing during that run.
  Parallel uses WP-14c's `ChartPath` line segments. Library callers can set
  `OpInput::projection` to `Projection::ChartNormal` to keep the raster
  search direction independent of the axis policy. The production adapter
  has a fixed setup axis and uses the tool-axis projection.
- `Waterline` uses `Projection::PerVertex` along the reference-axis contact
  normals for loops and `Projection::Fixed` along the level axis for flat
  rows. The rays go through the original level-solver tips and start one
  cutter radius plus two contact shares inward because camcore searches
  with a nonnegative parameter. The old surface-witness point seeding is
  gone. `Waterline::fixed(axis, feed)` supplies exact level-solver poses
  for a matching fixed axis and uses the shared checks and linker.
- The production registry still exposes `parallel_finish` and
  `waterline_finish`. WP-14d is needed for post-contact slope and selection
  clipping. Parallel and Waterline select slopes on the nominal references,
  and the app rejects face and containment selections. WP-50 owns app
  axis-policy authoring.

### Curved LeadLean blockers

Both dome operations use 12° lead and 9° lean on `xyzbc-head-head` with a
0.9 mm ball cutter and a 0.045 mm finishing tolerance. Both fail in
camcore's axis-policy stage before linking or posted replay. The ignored
end-to-end tests retain the shared gouge, collision, stock-rapid, leftover,
determinism and posted-replay gates for when the solver supports these
paths. Two ignored `dome_lead_lean_*` tests in
`crates/chipwise-cam/src/engine/tests/surface.rs` reproduce the failures
using only `camcore::pipeline::resolve`, one guide each, and the same dome,
assembly and machine.

```sh
cargo test --profile ci -p chipwise-cam --lib dome_lead_lean_ -- --ignored --nocapture
```

- Parallel reduces to a single chart-normal line at Y = −1.05 mm and
  guide Z = 0.45 mm. Orientation refinement exhausts its depth near
  X = −1.039373 mm with a 0.0045 mm interpolation allowance at assembly reach.
  A direct locator probe near this transition found that at X = −1.03 mm
  different seeds converge to vertex 839 and edge [839, 911], with
  requested axes about 0.023 radians apart. The mesh's facet and feature
  normals are piecewise constant, even inside analytically smooth sphere
  faces. In `precedence::with_contact`, feed `PassPoint::contact_normal`
  from a smooth, face-aware field. For this coupon, evaluate the
  `SurfaceHint::Sphere` normal at the contact witness and preserve the
  geometric witness for contact and clearance. Track a consistent branch
  along each smooth interval. Have orientation refinement split at a
  confirmed sharp transition if it cannot meet the orientation share.
- Waterline reduces to three vertices and their projection rays from the
  first loop. At the middle vertex, approximately
  `[0.051606, -0.093142, 0.520840]` mm, the directional locate changes
  from facet 2006 to facet 2178 to edge [66, 138] to facet 2211.
  The residual at assembly reach is 0.008733 mm on locate four and zero
  on locate five. The threshold is 0.001125 mm. Allow
  `precedence::iterate` to continue while it progresses toward the
  residual bound, seed consistently from neighboring accepted axes
  where available, and report cycles or ambiguous witnesses as
  convergence failures.

### Verification

- The full `scripts/check.sh` passed on `2981053` in the requested Nix
  shell with eight Cargo build jobs and the worktree target directory.
  It passed 960 Rust tests, 2,072 Python tests, 170 dashboard tests and
  the packaging checks. All five CAM fast acceptance cases passed with
  zero failing baseline changes.
- The focused app strategy run passed 11 tests and ignored the two curved
  replay tests and two isolated reproductions. Fixed-axis Parallel
  passed on the dome for ball, flat and bull cutters. The sphere slope
  limit stayed within the 1° test margin after slope run compaction.
  The ball cusp differed from the prediction by 0.017791 mm at 0.045 mm
  spacing with 100% probe coverage.
- The cone loops closed and nested top-down. Maximum analytic radius
  error was 0.000636 mm for flat and tilted-flat cuts and 0.000570 mm for
  ball. Stepped-block cleanup cut at exactly 0.23 and 0.77 mm with
  0.000 mm leftover on both flats. Refined dome waterlines measured a
  0.015216 mm maximum scallop against a 0.041 mm request.
- Both planar LeadLean paths passed the replay gates at 12° lead and
  9° lean, with zero measured gouge. Scoped leftover was 0.0725 mm for
  Parallel and 0.1175 mm for Waterline against a 0.135 mm gate.
- Raw surface points gouged by 0.08021 mm. Disabling flat detection failed
  the ledge replay gate. World-Z levels in the tilted setup failed the
  reference-axis check.

### Planning time

Wall time for `plan_and_link` on the `7d0ade9` integration, with the
optimized CI profile on Linux and the coupon tests run serially.

| Coupon | Operation | Seconds |
| --- | --- | ---: |
| Dome | Parallel, ball | 0.110 |
| Dome | Waterline, refined ball | 0.434 |
| Cone frustum | Waterline, flat | 0.457 |
| Stepped block | Waterline with flats | 0.119 |
| Disconnected cones | Waterline, region ordering | 0.366 |
| Planar coupon | Parallel, LeadLean | 0.011 |
| Planar coupon | Waterline flat cleanup, LeadLean | 0.063 |

The mold measurements use the same build and time a production app
preview with one operation enabled, after STEP import. The runs used
eight Rayon threads and the default vise fixtures. Other checks and
builds shared the machine. Pass 1 recorded 138.37 s for Parallel in a
separate run. The default floor is −13.0402 mm. At the shallow
−1.25 mm floor, Waterline planned 2,489.47 mm of validated cutting.

| Mold operation | Floor (mm) | Seconds | Result |
| --- | ---: | ---: | --- |
| Parallel | −13.0402 | 433.464 | Entry refusal at [−2.995, −18.360, 25.000] mm |
| Waterline | −13.0402 | 145.567 | Entry refusal at [42.407, −27.047, 34.000] mm |
| Waterline | −1.25 | 2.606 | Validated toolpath |

The default mold Parallel operation has no slope filter. The perf sample
of the pass-1 mold operation attributed 98.1% of sampled CPU cycles to
the clearance checker and its math, with `Edge::closest` and
`Solid::distance` the largest individual costs. A staged reproduction
on the rebased branch with both vise jaws spent under 0.004 s in pattern,
chart and axis setup combined, 3.847 s in contact, 282.099 s in clearance
certification, and 100.277 s in linking. It ended at the same entry refusal.

With the part and blank alone, the staged probe spent 1.676 s in
contact, 5.825 s in clearance certification, and 5.220 s in linking.
It reproduced the app's entry refusal at approximately
`[-2.995, -18.360, 25.000]` mm. The shared clearance checker refines a
near-minimum distance for Boolean clearance decisions. A threshold-only
check could skip that refinement when a conservative pose or sweep
lower bound exceeds the required clearance. Exact witness reporting
and unresolved bounds would still use the narrow phase.

For slope-limited rasters, ops-surface still evaluates the same batched
slope probes and emits only the endpoints of each kept chart interval.
The previous interior probe vertices forced redundant downstream
sampling on straight chart segments.
