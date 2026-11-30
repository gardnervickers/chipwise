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

### Mold preview performance

Pass 3 targeted at most 5 s per mold preview. The ignored app tests use
the finishing strategy and shared planner with one operation enabled, timing
preview after STEP import. These are serial cases on a Ryzen 9 5950X with
eight Rayon threads and the optimized CI profile. The baseline uses the
checker at `52f1461` and the candidate uses `6911682`. Other work shared
the host during some runs. Preview includes app overhead beyond the stages
shown.

| Mold operation | Fixtures | Floor (mm) | Checker | Pattern (s) | Contact (s) | Clearance (s) | Linking (s) | Preview (s) |
| --- | --- | ---: | --- | ---: | ---: | ---: | ---: | ---: |
| Parallel | Default vise | −13.0402 | Baseline | <0.001 | 2.107 | 209.463 | 83.102 | 295.029 |
| Parallel | Default vise | −13.0402 | Pass 3 | <0.001 | 0.869 | 1.001 | 1.905 | 4.916 |
| Parallel | Part and blank | −13.0402 | Baseline | 0.001 | 1.133 | 2.842 | 4.065 | 8.459 |
| Parallel | Part and blank | −13.0402 | Pass 3 | <0.001 | 0.939 | 2.173 | 1.079 | 4.478 |
| Waterline | Default vise | −13.0402 | Baseline | 1.471 | <0.001 | 92.254 | 2.652 | 96.852 |
| Waterline | Default vise | −13.0402 | Pass 3 | 1.035 | <0.001 | 1.482 | 0.756 | 3.558 |
| Waterline | Default vise | −1.25 | Baseline | 0.028 | <0.001 | 0.141 | 0.512 | 1.018 |
| Waterline | Default vise | −1.25 | Pass 3 | 0.163 | <0.001 | 0.322 | 0.560 | 1.508 |

A repeat on the same candidate took 3.309 s for default-vise Parallel,
4.494 s for default Waterline, and 0.829 s for shallow Waterline.

Both default-floor previews reached the same camcore entry refusal.
Parallel stopped at `[-2.9951171875, -18.36, 25]` mm and Waterline at
`[42.40651784740563, -27.047394026993025, 34]` mm. Shallow Waterline
produced 2,489.469629 mm of validated cutting in both runs. Entry
selection and the remaining ordered link search belong to camcore.

The old checker spent about 33 ms per detailed pose query on the two
production vise jaws at the Parallel entry with a 0.025 mm query
tolerance. The tool was axially separated from the jaws by 20 mm and
the sampled jaw gaps were 29.15 and 61.02 mm. The old scan subdivided
large triangles to refine those diagonal distances within tolerance.
In the isolated positive-gap profile, `Edge::closest`, `Solid::distance`,
and `Scan::cell` accounted for 75.8% of sampled cycles.

The checker now certifies Boolean queries with per-body separation
bounds and stops on a certified violation. Detailed Cartesian queries
can pair the box distance bound with a witness on the mesh. When the
tighter distance could change a swept or path interval decision, the
checker uses the original refinement and work limits. An open mesh still
requires its occupancy certificate. Its exterior test reuses the winding
estimate for the radius calculation and caches repeated probe samples
per mesh. The scene already reuses each mesh BVH and the tilted-axis
support tree. Camcore already schedules independent cutting passes with
Rayon.

The differential suite compares the original refinement and the new
pose, swept and path checks for 256 seeded poses and 128 translational
or rotating sweeps near the mold and jaws. It also covers tight hits and
misses, an interior hit, and a loose travel bound that must remain
unresolved under the original work budget.

The full `scripts/check.sh` passed once on `6911682` in the requested
Nix shell. It passed 976 Rust tests, 2,072 Python tests, 170 dashboard
tests, and the fixtures and packaging checks. All five fast CAM
acceptance cases passed with zero failing baseline changes.

Reproduce the preview timings from the worktree in the project shell.
[Timing harness](../../../crates/chipwise-cam/src/engine/tests/timing.rs)

```sh
env RAYON_NUM_THREADS=8 CARGO_BUILD_JOBS=8 CARGO_TARGET_DIR="$PWD/target" \
  nix develop "$HOME/src/github.com/gardnervickers/chipwise" -c \
  cargo test --profile ci -p chipwise-cam --lib mold_timing_ -- \
  --ignored --nocapture --test-threads=1
```

For slope-limited rasters, ops-surface still evaluates the same batched
slope probes and emits only the endpoints of each kept chart interval.
The previous interior probe vertices forced redundant downstream
sampling on straight chart segments.

### WP-14d Selection follow-up

Parallel passes are generated against the framework's resolved region. The
resolver applies face, slope and height limits to the contact witness after
axis policy and contact location. The operation supplies these limits through
`OpInput::with_selection`. The old strategy-specific slope fields and sampler
have been removed.

Fixed Waterline keeps the level solver's tool-tip positions. It supplies
contact witnesses on the level loops and flat rows when the selection
requires them. With spatial constraints alone, it sends the same geometry as
check-only guides so the resolver can sample and split them. Waterline with a
changing tool axis continues to use projected guides and resolves the final
contact before filtering. Both strategies retain the full part for contact
and swept clearance.

The app resolves authored and workbench face picks to STEP mesh face IDs.
Edge picks use the geometry picker's shared tessellated boundary samples to
identify incident faces. Recognized features contribute their defining faces. A workbench rectangle
constrains the tool center in setup XY. Job JSON can also supply the
`height` pair and `avoid` list in the camcore Selection format through
operation overrides. Physical avoid zones are checked during linking.
Chart avoid boundaries constrain cutting motion.

Selection splits waterlines at surviving samples and checks containment on
the intervening chords. The framework does not insert exact boundary
crossings or certify face and slope changes between contact witnesses. The default `On` mode traces a boundary at the operation depth. It
does not trace the boundary at every waterline level.

The mold dome replay uses a local stock remnant on the cap and the complete
mold mesh for protection. The dome-only raster still needs an approach from
roughed stock. The production linker refuses the same operation from the
full blank. The curved LeadLean solver limits recorded above still apply.

The focused app suite passed 38 tests with 12 existing ignores. The selected
mold raster measured 0.000 mm gouge and had zero collision and stock-rapid
events. The 0–30° sphere raster reached 28.272°. Contained waterline tests
kept the 0.17 and 0.47 mm level cuts and the 0.23 and 0.77 mm flat cuts inside
the boundary. Posted replay passed all safety gates within the existing
tolerances.
The workbench API regression now expects a generated parallel operation for
selected faces and checks that the tool, floor and containment survive. Its
previous refusal asserted the restriction removed by this follow-up. The
fast Lab run passed all six cases with zero failing baseline changes.
