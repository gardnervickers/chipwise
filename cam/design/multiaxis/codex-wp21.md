# WP-21 brief: 2D contour and profiling

Read `cam/design/multiaxis/cam-library-plan.md` sections 4.5, 5.9, 6.1 (the
"2D contour" row and "standard gates"), 6.3 ("Wrapped trace, pocket,
contour"), 7, the generality gate and "First strategies" in section 8, 8A.3,
8A.4, 8A.6, and the WP-21 row, and `cam/design/multiaxis/conventions.md`.
Read `crates/chipwise-gate/README.md` and its tests for how a strategy runs
end to end today. This brief narrows them.

## Goal

Profiling as a real strategy on the new engine, written once in its general
form: "follow a boundary on a chart with a tool-axis policy". The same
strategy code must produce a planar contour at Z-up and at any fixed (3+2)
tilt, a wrapped contour on the cylinder chart, and a contour with the tool
tilted by an axis policy on the 5-axis test profiles. No orientation special
cases. It is registered in the app's `NextRegistry` for the existing
`contour` operation kind so the bracket, manifold and mold samples profile
end to end in the app (toolpath, simulation, post, setup sheet). Gardner is
waiting to try this in the app, so the app path matters as much as the
library.

## Owned paths

- `crates/chipwise-ops-prismatic/src/contour*` (a module or `contour/`
  directory), the crate's `lib.rs` (one `pub mod contour;` line) and
  `Cargo.toml` dependency lines, `tests/contour*` and
  `tests/fixtures/contour*`.
- In `crates/chipwise-cam`: a new adapter module `src/engine/contour.rs`
  (plus `src/engine/contour/tests.rs`), the one registration line in
  `NextRegistry::production()`, `Cargo.toml` dependency lines, and the
  smallest hooks elsewhere in the crate.
- `cam/acceptance/metrics/contour/` baseline files.
- Server tests in `crates/chipwise-cam-server` that assume the production
  registry is empty: update their expectations, nothing else there.
- This brief.

WP-20 (facing and trace) is landing in parallel in the same crates. It adds
`src/facing.rs` and `src/trace.rs` to chipwise-ops-prismatic,
`src/engine/facing.rs` to chipwise-cam, a `chipwise-ops-prismatic` dependency
in chipwise-cam's `Cargo.toml`, a `resolved_setup` field on `NextPlanInput`,
and the same server-test updates. Keep your edits to shared files (`lib.rs`,
`Cargo.toml`, `engine.rs`, server tests) minimal and line-local so the merge
is trivial. Do not depend on facing or trace code.

Do not edit `crates/chipwise-camcore`, `crates/chipwise-geom`,
`crates/chipwise-contact`, `crates/chipwise-stockview`, `crates/chipwise-post`,
`crates/chipwise-kinematics`, `crates/chipwise-gate*` or `scripts/`. WP-14d
(Selection: target faces, containment Center/Inside/Outside/On, avoid zones,
slope and height) and chart unification are editing those right now. If you
need something they do not provide, write the gap in a `## Upstream gaps`
section at the end of this brief (what, why, smallest API that would do) and
work around it inside your own files, or skip that sub-case with an ignored
test that names the gap. Strategies never depend on each other or on app
crates; `chipwise-camcheck` is a dev-dependency only. Run
`python3 scripts/check_crate_layers.py`.

## Port source

Upstream camlib (MIT) at the pinned revision is the port source:
`nix develop -c python cam/scripts/fetch_camlib.py --port-source`. Relevant
files: `src/contour.rs`, `src/contour/tabs.rs`, `src/contour/entry.rs`,
`src/profiles.rs`, `src/entry.rs`, `src/planar.rs`. Port behaviour, not
structure: the new engine already has most of the geometry. Use what is on
main first and port only what is missing, with the MIT attribution header
from conventions.

What main already provides (read these before writing anything):

- camcore WP-14c: curve passes, arcs and helices in passes, `ContourPath`
  (`crates/chipwise-camcore/src/pattern/contour_path.rs`) with tabs and
  projection modes, and the arc-preserving lowering and post path.
- geom2d (`crates/chipwise-geom/src/plane2d/`): arc-preserving offset rings
  with collapse (`offset.rs`, `profile.rs`), open-edge classification
  (`edges.rs`), leads (`leads.rs`), tabs (`tabs.rs`).
- Charts (`PlaneChart`, `CylinderChart`), axis policies, the pipeline and
  `StandardLinker`.

## Strategy requirements

1. **Inputs.** Boundary loops on a chart (closed and open), side
   (outside, inside, on), climb or conventional, top and final depth,
   stepdown with even levels and last level exactly at the final depth,
   radial stock to leave, optional finishing passes (count and stepover) and
   a spring pass, tabs (count or spacing, width, height, shape as geom2d
   supports, placement avoiding corners), lead-in and lead-out (arc with
   fallback to line, then to plunge only where the entry point is in air or
   already cleared), and compensation mode (`Computer`, or `Wear`: path
   at the nominal tool radius and G41/G42 emitted for a wear-only offset).
   Validate everything; return typed `PlanError`s with location, never
   panic.
2. **Offsets.** Offset the boundary by tool radius plus stock to leave on the
   chosen side with the geom2d arc-preserving offset. Arcs must survive from
   the offset ring through the pass, linking, lowering and post as G2/G3 in
   the posted program; test that explicitly. Handle collapse (offset ring
   vanishes or splits) with a clear result: skip with a note, or refuse if
   nothing remains.
3. **Boundaries.** Today, derive boundaries from the operation's resolved
   targets in the app (the same geometry the old engine used for contour).
   When WP-14d's `Selection` lands on main, boundaries must come from a
   Selection (target faces with containment). Shape the strategy input as a
   list of chart-space loops plus side so that switch is a change in the
   adapter, not in the strategy. If 14d has landed when you start
   (`git log origin/main`), use it directly.
4. **Tabs.** Tabs on the final levels only, with stated width and height,
   placed per geom2d's tab planner; the tool ramps or steps over each tab as
   `ContourPath` supports. Not on finishing or spring passes unless asked.
5. **Ordering and links.** Levels per loop or loops per level as an option
   (default: depth-first per loop for outside profiles), stay-down between
   levels on the same loop when the ramp is in cleared material, through
   `StandardLinker`; no rapid through stock.
6. **Generality.** The strategy takes a `&dyn Chart` and an axis policy. Test
   the same coupon at Z-up and at a compound tilt (25 degrees about X then 40
   about Z) and show part-frame results agree within tolerance. Wrapped
   contour on the `CylinderChart` on `xyza-table`, crossing the seam. One
   5-axis coupon where the tool is tilted by an axis policy (for example
   `LeadLean` or `TowardPoint`) on one of the 5-axis test profiles. If one of
   these needs special code, do not special-case; leave an ignored test and
   explain in Upstream gaps.

## Oracle tests (D9)

`chipwise-camcheck` coupons and the standard gates (valid path, lowering,
zero gouge beyond tolerance, zero collisions, zero rapids through stock,
leftover on the target inside tolerance plus two spacings, deterministic
bytes across thread counts). Fast tier within the conventions budget; slow
cases `#[ignore]`.

- Wall position within tolerance against the analytic boundary on a
  coupon with straight walls, convex and concave arcs, and an inside pocket
  wall (outside and inside sides).
- Multiple depths reach the floor in the stated number of levels.
- Tabs present in the simulated stock with the stated width and height.
- Arcs survive to G2/G3 in the posted program (count them; a circular boss
  must post as arcs, not segments).
- Wear compensation: posted program has G41/G42 and G40 at the right places,
  path is at the nominal radius, and the simulator with a stated wear offset
  puts the wall at the expected position (or, if the simulator cannot apply
  wear offsets, say so and check the path geometry).
- Lead-in starts in air or cleared stock; no plunge into stock.
- Tilt, cylinder seam and 5-axis cases as above.
- Mutations that must fail at the expected gate: wrong offset side (wall
  gouge), tool radius not applied (gouge), tab height zero (tab check),
  stepdown skipping the last level (floor leftover), arcs flattened to lines
  (arc-count check), lead-in inside stock (air-entry check).
- Metrics baseline committed under `cam/acceptance/metrics/contour/`.

## App adapter

`NextRegistry` is the only planner. A strategy supplies a camcore `OpInput`;
the app plans it through `chipwise_gate::chain::plan_and_link`, then lowers
and posts in `crates/chipwise-cam/src/chain.rs` (shared inputs in
`src/engine/environment.rs`). Implement `NextPlanner` for `contour` in
`src/engine/contour.rs` and register it with the one line in
`NextRegistry::production()`. Use
`registered_operations_contribute_canonical_toolpaths_in_job_order` in
`src/engine/tests.rs` (the stand-in strategy on the bracket) as the template.

Map the existing contour operation fields from `operation_catalog()` and
`cutting.rs` (tool, stepdown, side, direction, stock to leave, finishing,
tabs, leads, `profile_entry`, compensation if present) and the setup's mount
to the strategy inputs. Use the setup's tool axis, not a hard-coded Z, so a
bottom or side setup profiles the right way. If an operation field has no
strategy equivalent, list it in the module docs. Return a planned operation
or a typed `NextPlanError` with stage and location.

End-to-end check: for each sample part in `cam/samples/` (bracket, manifold,
mold), plan a job with its contour operation(s) through the app exactly as
the stand-in test does (toolpath, simulation, posted program decode, setup
sheet), and assert: valid toolpath, wall position against the target within
tolerance, floor reached, arcs posted as G2/G3 where the boundary has arcs,
no gouge, no collision. Add it as a test in `chipwise-cam` (ignored if
slow). Report plan times. Write a test helper that saves the planned job for
each sample (env var for the output directory, as WP-20 did) so the reviewer
can open it in the workbench.

## Process

Work in this worktree on branch `wp21`. Commit with `robo-git commit` in
reviewable steps (strategy and coupons, then app adapter). Run focused tests
and `nix develop /home/gvickers/src/github.com/gardnervickers/chipwise -c
scripts/check.sh --fast` while iterating, with `CARGO_BUILD_JOBS=8` and
`CARGO_TARGET_DIR=$PWD/target`. Do not run the full suite; the reviewer does.
Do not push. Finish by appending a `## Status` section to this brief: what
passes, plan times, measured numbers against thresholds, mutations and where
they failed, and any Upstream gaps.

## Upstream gaps

- **Selection.** WP-14d was absent from the starting `origin/main`. The app
  adapter uses the resolved STEP target loops. The Selection adapter needs
  target boundary chains and the containment side in setup chart coordinates,
  with avoid regions available to the shared planner.
- **Wear.** Chart passes cannot carry controller compensation intent, and the
  TCP post and replay have no wear-offset handling. The smallest handoff is a
  checked lead and motion interval with its `CompensationSide`, a wear-only
  register assignment, and a `G40` exit that the post and decoder both honor.
  Wear uses the nominal tool-centre geometry. The app refuses wear posting
  with a typed diagnostic. The G41/G42 oracle is ignored pending this handoff.
- **Exact rectangular tab edges.** Chart paths require positive chart travel
  for a depth change. Rectangular tabs use a steep ramp whose horizontal run
  is one eighth of the fitting share or less. An axial-only segment with a
  constant chart coordinate would allow the exact step.
- **Offset diagnostics.** `Contour::prepare` returns collapse and split
  diagnostics alongside passes and checks the offset approximation against
  the fitting budget. The shared `Pattern` interface returns passes alone.
  A pattern result with notices and measured tolerance use would let the app
  show the skipped-offset notes and the canonical report include the
  construction bound.
- **Links to recently cleared material.** The standard linker checks stay-down
  moves against its current stock snapshot. It refreshes the snapshot after
  a batch of pieces. An optional per-piece refresh or a swept-volume
  certificate for the most recent cut would let it use newly cleared stock
  within the same batch.
- **Workbench and Lab.** Native settings accept contour side and finishing
  count. Exposing both through browser edits requires the server parameter
  mapping. The strategy-local coupon tests emit the tracked camcheck reports.
  A Lab case provider that accepts strategy-supplied paths would let the Lab
  discover these coupons without a harness dependency on the strategy.

## Status

The strategy and app adapter are on `wp21`. The app registers Contour under
its existing native kind, `outside_profile`. The chart supplies the coordinates
and metric. The axis policy, contact checks, linker and post use the shared
pipeline. The library supports open and closed boundaries and position-based
holding tabs. The app reads closed resolved STEP loops and derives the tool
axis from the setup mount. The app regression exercised a bottom setup and
checked the mounted tool axis on its cut moves.

Five strategy unit tests passed. Eleven focused contour checks passed,
including the fine planar wall reports. One wear-post check remains ignored.
The compound pose preserved inverse-mapped cut coordinates within
0.00000001 mm. Posted program bytes matched with one and four Rayon threads.
All coupon references recorded zero collisions and rapids through stock.
The strict gouge limit was 0.05 mm. The compound run measured 0.010716 mm and
the other reference runs measured zero.

| Coupon | Plan time | Posted replay evidence |
| --- | ---: | --- |
| Mixed exterior boss | 36.3 ms | Three levels at −0.3, −0.6 and −0.9 mm. Fast wall errors were 0.016027 mm straight, 0.020512 mm convex and 0.011877 mm concave against 0.17 mm. Fine errors were 0.005, 0.012096 and 0.009 mm against 0.12 mm. Floor error was zero and 21 arcs posted. |
| Circular outside boss | 67.5 ms | Four arcs posted. Wall error was 0.020 mm against 0.17 mm. |
| Circular inside pocket | 44.1 ms | Four arcs posted. Fine wall and floor errors were 0.008738 and 0.010714 mm against 0.12 mm. |
| Holding tab | 35.1 ms | Height and width errors were 0.030 and 0.040 mm against 0.11 mm. |
| Compound tilt | 74.6 ms | Rotating 25° about X and then 40° about Z gave at most 0.007665 mm scoped leftover against 0.17 mm. |
| Cylinder seam, `xyza-table` | 1,097 ms | Compensated profile crossed the seam with the expected signed winding. Leftover was 0.033328 mm against 0.41 mm. |
| Five-axis ring, `xyzac-table-table` | 41.3 ms | `TowardPoint` varied the tool axis. Leftover was 0.090 mm against 0.17 mm. |
| Air lead | 19.6 ms | The selected arc lead began outside the blank. Axial approach ended in air. |

| Mutation | Expected gate and observed failure |
| --- | --- |
| Wrong offset side | Posted gouge reached 0.445312 mm against the 0.05 mm strict limit. |
| Missing cutter radius | Posted gouge reached 0.445312 mm against the same limit. |
| Zero tab height | The missing tab left a 0.21 mm height error against the 0.11 mm limit. |
| Last level skipped | The floor probe found 0.30 mm of leftover against the 0.11 mm limit. |
| Flattened cut arcs | The post emitted zero cut arcs against the minimum of two. |
| Lead starts in stock | The linker returned `NoAdmissibleEntry` at the mutated start, (−0.8, 0.0, 0.02) mm. |

The ignored app sample test passed for the default-vise bracket, manifold and
mold jobs in 20.24 s, including STEP import and posted replay. Each produced
a setup sheet, reached its resolved floor in the canonical path and posted
eight arcs from 32 canonical points. Posted simulation used 0.5 mm spacing and the job's 0.1 mm
tolerance, giving a 1.1 mm wall and floor gate. All samples recorded zero
gouge, collisions and rapids through stock.

| Sample | Plan time | Wall error | Floor error | NC bytes |
| --- | ---: | ---: | ---: | ---: |
| Bracket | 1,251.773 ms | 0.13444 mm | 0 mm | 1,013 |
| Manifold | 998.367 ms | 0 mm | 0.20000 mm | 1,046 |
| Mold | 1,305.270 ms | 0 mm | 0 mm | 996 |

The bracket, mold and cylinder coupon exceeded the initial 1 s planning
target on this run. Metrics are under `cam/acceptance/metrics/contour/`.
The contour coupon snapshots use `.baseline.json` so the built-in acceptance
diff leaves them with the strategy test harness. Set
`CHIPWISE_CONTOUR_METRICS_DIR` to regenerate coupon reports.

Run the app sample test with `CHIPWISE_CONTOUR_SAMPLE_OUT` to write workbench
jobs. This run saved the three jobs under `/tmp/chipwise-wp21-samples`. Both
the app CLI and the local Workbench API reopened each job with a generated
contour. The focused server checks passed for registry membership, workbench
output, empty-program views, CLI posting, setup sheets and workspace restart.

The crate-layer and formatting checks passed. The project `--fast` run
passed its Rust tests. After the baseline suffix change, the incremental
fast run passed the built-in acceptance diff with zero failing changes and
all 2,072 Python tests. The frozen feeds fixture check passed.

## Pass 2: plan speed

Gardner's standing rule: toolpath generation must be extremely fast. The
samples currently take 1.0 to 1.3 s to plan one contour, while the coupons
take 20 to 70 ms, so most of the time is probably outside the strategy.

1. Profile the sample contour plan (bracket, manifold, mold) with the
   ignored app sample test or a small bench, `--profile ci`. Break the time
   down by stage: target recognition and boundary resolution, offsets and
   pattern, contact and clearance scene build, pipeline checks, linking,
   stock view, validation. Use `perf` (available through `nix shell
   nixpkgs#perf`) or timing spans; report the table.
2. Fix it. Budget: at most 250 ms per sample contour plan warm, aiming for
   under 100 ms. Fix freely in your own files. For shared crates (camcore,
   contact, gate, stockview, geom), behaviour-preserving changes are allowed
   when they are local (caching a scene or BVH that is rebuilt per call,
   avoiding redundant tessellation or resampling, parallelism with
   deterministic output) and canonical and posted bytes stay identical; list
   every shared-crate change in the status. WP-14d is editing camcore's
   pipeline and select modules now, so keep camcore edits small.
3. Gate: record warm and cold plan time per sample in
   `cam/acceptance/metrics/contour/workbench-samples.json` and assert the
   250 ms warm budget in the sample test. Also add the coupon plan times to
   the coupon metrics if not already there.
4. Rerun focused tests and `scripts/check.sh --fast`. Replace the Status
   section's timing tables with the new numbers and add the profile
   breakdown before and after. Commit; do not push.
