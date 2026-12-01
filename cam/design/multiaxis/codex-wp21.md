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

The strategy and app adapter are on `wp21-speed`. The app registers Contour under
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
the other reference runs measured zero. The rebased pre-change and final
coupon runs produced identical non-timing replay reports.

| Coupon | Plan time | Posted replay evidence |
| --- | ---: | --- |
| Mixed exterior boss | 14.090 ms | Three levels at −0.3, −0.6 and −0.9 mm. Fast wall errors were 0.016027 mm straight, 0.020512 mm convex and 0.011877 mm concave against 0.17 mm. Fine errors were 0.005, 0.012096 and 0.009 mm against 0.12 mm. Floor error was zero and 21 arcs posted. |
| Circular outside boss | 16.385 ms | Four arcs posted. Wall error was 0.020 mm against 0.17 mm. |
| Circular inside pocket | 12.202 ms | Four arcs posted. Fine wall and floor errors were 0.008738 and 0.010714 mm against 0.12 mm. |
| Holding tab | 2.206 ms | Height and width errors were 0.030 and 0.040 mm against 0.11 mm. |
| Compound tilt | 9.992 ms | Rotating 25° about X and then 40° about Z gave at most 0.007665 mm scoped leftover against 0.17 mm. |
| Cylinder seam, `xyza-table` | 233.112 ms | Compensated profile crossed the seam with the expected signed winding. Leftover was 0.033328 mm against 0.41 mm. |
| Five-axis ring, `xyzac-table-table` | 5.219 ms | `TowardPoint` varied the tool axis. Leftover was 0.090 mm against 0.17 mm. |
| Air lead | 0.517 ms | The selected arc lead began outside the blank. Axial approach ended in air. |

| Mutation | Expected gate and observed failure |
| --- | --- |
| Wrong offset side | Posted gouge reached 0.445312 mm against the 0.05 mm strict limit. |
| Missing cutter radius | Posted gouge reached 0.445312 mm against the same limit. |
| Zero tab height | The missing tab left a 0.21 mm height error against the 0.11 mm limit. |
| Last level skipped | The floor probe found 0.30 mm of leftover against the 0.11 mm limit. |
| Flattened cut arcs | The post emitted zero cut arcs against the minimum of two. |
| Lead starts in stock | The linker returned `NoAdmissibleEntry` at the mutated start, (−0.8, 0.0, 0.02) mm. |

The ignored app sample test plans the default-vise bracket, manifold and mold
jobs. Each produced a setup sheet, reached its resolved floor in the canonical
path and posted eight arcs from 32 canonical points. Posted simulation used
0.5 mm spacing and the job's 0.1 mm tolerance, giving a 1.1 mm wall and floor
gate. All samples recorded zero gouge, collisions and rapids through stock.
The canonical toolpath JSON and posted NC SHA-256 hashes match the rebased
pre-change planner on all three parts.

Cold time starts with an already imported STEP part and a fresh planner.
Warm time is the median of three full contour generations with recognized
targets cached. Each trial clears the operation path cache and asserts that
the strategy ran and reused the recognized targets. STEP import, lowering,
posting and posted replay run outside the timed interval. The 250 ms gate
applies to the warm median.

| Sample | Cold plan | Warm plan | Wall error | Floor error | NC bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Bracket | 263.591 ms | 153.203 ms | 0.13444 mm | 0 mm | 1,046 |
| Manifold | 186.106 ms | 123.242 ms | 0 mm | 0.20000 mm | 1,078 |
| Mold | 374.920 ms | 118.379 ms | 0 mm | 0 mm | 1,028 |

### Planning profile

These wall-clock spans are in milliseconds from the `ci` profile on a
Ryzen 9 5950X with eight Rayon threads. Each warm row shows the trial with
median total time. Scheduler load varied across runs. The timings above
come from the final acceptance run with the same thread count.

| Sample and run | Target recognition and boundary | Offsets and pattern | Contact and scene build | Pipeline checks and arc rejoin | Linking | Stock view | Validation | Total |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket before, cold | 63.71 | 0.11 | 2.92 | 348.94 | 82.69 | <0.01 | 0.02 | 506.56 |
| Bracket after, cold | 57.67 | 0.09 | 2.20 | 145.65 | 50.83 | <0.01 | 0.05 | 262.85 |
| Bracket before, warm | 1.88 | 0.09 | 2.87 | 322.25 | 81.90 | <0.01 | 0.02 | 415.43 |
| Bracket after, warm | 2.70 | 0.13 | 3.00 | 166.31 | 50.31 | <0.01 | 0.04 | 233.06 |
| Manifold before, cold | 41.07 | 0.09 | 3.11 | 206.96 | 53.04 | <0.01 | 0.03 | 311.06 |
| Manifold after, cold | 41.88 | 0.09 | 2.25 | 72.84 | 38.12 | <0.01 | 0.08 | 161.89 |
| Manifold before, warm | 1.35 | 0.10 | 3.07 | 214.64 | 53.09 | <0.01 | 0.04 | 279.17 |
| Manifold after, warm | 1.59 | 0.09 | 2.93 | 75.59 | 37.89 | <0.01 | 0.04 | 126.79 |
| Mold before, cold | 280.34 | 0.10 | 13.94 | 167.42 | 39.86 | <0.01 | 0.02 | 515.16 |
| Mold after, cold | 291.43 | 0.13 | 10.96 | 71.32 | 41.14 | <0.01 | 0.04 | 428.69 |
| Mold before, warm | 13.68 | 0.09 | 14.09 | 184.92 | 40.87 | <0.01 | 0.02 | 266.29 |
| Mold after, warm | 17.88 | 0.14 | 13.94 | 67.07 | 33.60 | <0.01 | 0.02 | 149.65 |

Target time includes setup geometry, operation normalization and the contour
adapter's boundary resolution. Scene time includes mesh and tool-library
preparation and BVH construction. The one-operation jobs start in analytic
stock. Stock querying during motion checks is included in the pipeline and
linker spans. Total time also includes cache keys, output assembly and other
app overhead.

Shared-crate changes

- `chipwise-camcore` checks input poses and adjacent sweeps in parallel for
  check-only passes with fail-on-collision. Results are consumed in sample
  order and a changed adjacency is checked directly. Arc rejoin and the
  linker's cutting-arc sweeps also run in parallel with ordered results.
- `chipwise-contact` caches exact nearest points and distance-independent
  occupancy calculations for open mesh probes. Every radius still uses the
  caller's distance. The cache test checks repeated points with distinct
  distances across threads. The clearance scene exposes the part mesh's
  existing BVH.
- `chipwise-gate` reuses the clearance scene's part BVH for contact queries.

Metrics are under `cam/acceptance/metrics/contour/`. Set
`CHIPWISE_CONTOUR_SAMPLE_OUT` to write the Workbench jobs and sample metrics.
Pass 1 reopened all three saved jobs with the app CLI and the Workbench API.
Set `CHIPWISE_CONTOUR_METRICS_DIR` to regenerate the coupon reports, including
their measured plan times. The tracked `.baseline.json` snapshots retain
region summaries using the same compaction as the general acceptance suite.

`scripts/check.sh --fast` passed crate layers, formatting, the affected Rust
tests, and all 2,072 Python tests. The CAM fast acceptance diff reported zero
failing changes.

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

## Pass 3: safe engagement from the incoming stock

Problem found in the app try-out: the workbench's outside profile gets
finishing cutting data from the feeds model (`profile_finishing`: 0.3 mm
radial stepover, depth up to the flute length, 5,000 mm/min on the 12 mm
end mill). That is right for a flank finish after roughing, but no roughing
strategy exists yet and the contour does not look at what it is cutting.
On the Mold the default therefore slots the full 12 mm tool width 15 mm deep
at finishing feed. A default must never do that.

Requirement: the contour plans its engagement from the incoming stock, the
way a machinist would, and the defaults are safe on every sample.

1. **Measure engagement.** For each level, compare the final offset ring
   with the incoming stock section on the chart (the `StockView` the
   pipeline now provides, in-process stock on main; blank when there is no
   earlier operation). Radial stock to remove = how far the stock extends
   beyond the finished wall (outside the cutter's finish ring on the cut
   side), measured along the offset normal. Where the stock does not reach
   the ring (air), nothing extra is needed.
2. **Rough before finishing when needed.** If the radial stock exceeds the
   finishing stepover (plus tolerance), add roughing rings outward from
   the finish ring at the roughing stepover until they clear the stock
   (clip rings to the stock section, opening them where they run in air so
   they start from air; use geom2d open-edge classification and leads),
   each at the roughing stepdown, then the finishing pass(es) at full depth
   or at the finishing stepdown. Order rings from the outside in so each
   ring's engagement is bounded by the stepover, except the first ring if
   it starts in solid stock, which is a slot: its stepdown must be the
   feeds model's slotting depth. Never exceed the stated radial engagement
   on any cutting move except that bounded first slot.
3. **Cutting data.** Get roughing stepdown, stepover and feed (and slotting
   depth and feed) from the feeds model in `crates/chipwise-cam/src/cutting.rs`
   for the same tool and material, as the old engine's roughing kinds did.
   If the pipeline's `MoveFeeds` cannot carry different feeds per pass,
   look for the smallest framework-respecting way (per-pass feed override,
   or separate move kinds) and, if that needs a camcore change, keep it
   additive and small (WP-14d is editing camcore) or use the conservative
   roughing feed for every pass and note it under Upstream gaps. Expose the
   roughing values as authored overrides like the other contour fields.
4. **When it would be unreasonable**, for example more than some bound of
   rings (say the wall is 50 mm from the stock), still plan it if it is
   safe, but add an operation note suggesting an adaptive or roughing
   operation. Refuse only when no safe entry exists, with the location.
5. **Readouts.** The operation's readouts (stepdown, feed, cycle time) must
   describe what is actually cut, roughing included, so the inspector does
   not show 29 mm at 5,000 mm/min for a path that roughs at 6 mm.
6. **Tests.** Coupon: a boss inside a blank with 10 mm of stock on each side;
   assert via simulation that radial engagement never exceeds the roughing
   stepover (plus tolerance) after the first ring, axial depth of any slot
   at most the slotting depth, wall position and floor as before. Same
   coupon with stock already within the finishing stepover: no roughing
   rings (output identical to the finishing-only path). The Mold, Bracket
   and Manifold default jobs: no full-width cut deeper than the slotting
   depth, recorded max engagement in the sample metrics. Mutation: disable
   roughing rings and the engagement gate must fail. Keep the 250 ms warm
   plan budget on the samples.
7. Run focused tests and `scripts/check.sh --fast` (not the full suite).
   Append a `## Pass 3 status` section with numbers. Commit with
   `robo-git commit`; do not push.

## Pass 3 status

The Workbench exterior profile now reads the stock snapshot supplied by the
pipeline. The planner measures the stock band around the compensated wall and
uses the projection above each cut level to include material the cutter could
encounter on approach. It opens each roughing ring at its longest accessible
air gap or ramps along the ring itself. The outer ring uses slotting limits
when side engagement cannot be certified. A near-net analytic blank and a
near-net in-process dexel snapshot both reproduced the original finishing-only
canonical path exactly.

The feeds model resolves roughing and slotting for the selected tool and
material. Roughing stepdown, stepover and feed are editable. The Workbench
shows the generated depths and feed rates by pass type and gets cycle time
from the lowered program. A roughing contour uses a common spindle speed and
scales the modeled feeds to preserve chip load at that speed. More than 12
roughing rings on one boundary produces an operation note suggesting adaptive
or dedicated roughing.

| Default profile job | Cold plan | Warm median | Peak radial engagement | Peak full-width depth | Roughing depth and feed | Posted cycle |
| --- | ---: | ---: | ---: | ---: | --- | ---: |
| Bracket | 153.516 ms | 87.063 ms | 0.798 mm | 0.000 mm | 10.000 mm at 3,991 mm/min | 234.670 s |
| Manifold | 154.309 ms | 166.350 ms | 1.073 mm | 0.000 mm | 11.567 mm at 3,046 mm/min | 235.511 s |
| Mold | 490.243 ms | 155.571 ms | 1.073 mm | 0.000 mm | 10.000 mm at 3,046 mm/min | 227.123 s |

Merged `origin/wp21-speed` and then `origin/main`, retaining WP-14d selection,
avoid checks, work counts and stage timings alongside Pass 3 roughing and the
upstream in-process stock changes. Restored parallel pose and sweep checks for
check-only passes that fail on collision. Selection and avoid checks stay in
the ordered loop. The resolver merges work counts for the results it uses and
rechecks a chord if its predecessor changed. The three samples reproduced the
canonical and posted SHA-256 hashes from both the merged serial resolver and
the prior Pass 3 run. A focused one-thread versus four-thread check also
matched canonical bytes, work counts and avoid diagnostics with selection
enabled. Shared-host `uptime` load averages (1/5/15 minutes) were
25.76/27.74/30.63 at the start and 26.12/27.72/30.58 at the end.

Like Pass 2, each sample isolates the exterior profile in its default vise
setup and begins with the analytic blank. The runs use eight Rayon threads
with the `ci` build profile. Each warm trial regenerates the contour with
recognition cached. The warm median budget is 250 ms. The engagement replay
uses a 0.25 mm dexel pitch and axial sample
spacing, 16 angular probes and at most 1.25 mm between path samples. The modeled
slotting depth is 4.125 mm on all three jobs. Posted replay recorded zero gouge,
collisions or rapids through stock. Maximum wall error was 0.134 mm on Bracket
and maximum floor error was 0.200 mm on Manifold, both within the 1.1 mm sample
gate. The full sample evidence is in
`cam/acceptance/metrics/contour/workbench-samples.json`.

The stock-aware pattern covers compensated closed exterior profiles on planar
charts with a chart-normal tool axis. The analytic projection is exact for box
blanks and coaxial cylinders. In-process and oblique cylinder sections use the
StockView height query on a sampled grid, so the section reflects the stock
model's spatial resolution. The existing contour strategy still supports the
other contour modes.

Shared changes include projected stock sections in `chipwise-stockview` and
directed open-edge classification in `chipwise-geom`. `chipwise-camcore`
checks exact planar curves for constant axes and honors prepared entries and
pass order. It shares fixed-scene arc checks between resolution and linking.
`chipwise-contact` certifies separated moves from fixed-axis swept bounds before
running detailed sweeps. Stock clearance and fixture checks remain active.

The Ø10 mm boss coupon starts with 10 mm of radial stock and cuts 4 mm deep
using a Ø4 mm tool. Its plan took 75.032 ms in the focused run. Chronological
replay measured 0.609 mm peak radial engagement after the first ring against a
0.850 mm limit, with zero full-width cutting. The posted wall error was
0.020 mm and the floor and outer collar probes found zero leftover. Disabling
roughing produced a 4.000 mm slot at (−7.0, −14.7, −4.0) mm. The slotting model
allowed 0.500 mm, with a 0.063 mm allowance for axial replay sampling.
The eight existing fast contour coupons matched their previous replay
reports after timing fields were removed.

`scripts/check.sh --fast` passed with 847 Rust tests and 2,072 Python tests.
The CAM acceptance diff reported zero failing changes. The focused contour,
pipeline, collision and four Workbench inspector tests passed.
