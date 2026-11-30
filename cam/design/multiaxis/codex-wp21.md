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
