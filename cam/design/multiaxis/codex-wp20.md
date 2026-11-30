# WP-20 brief: facing and trace

Read `cam/design/multiaxis/cam-library-plan.md` sections 4.5, 6.1 (Facing and
Trace rows and "standard gates"), 7, the generality gate and "First
strategies" in section 8, 8A.3, 8A.4, 8A.6, and the WP-20 and WP-50 rows, and
`cam/design/multiaxis/conventions.md`. Read `crates/chipwise-gate/README.md`
and its tests for how a strategy runs end to end today. This brief narrows
them.

## Goal

Facing and trace as real strategies on the new engine, written once in their
general form: the same strategy code runs at Z-up, at any fixed (3+2) tilt,
and on the cylinder chart where that makes sense. Facing is registered in the
app's `NextRegistry` so a user can pick the `next` engine for a facing
operation and get a canonical preview on the sample parts. This is likely the
first strategy Gardner can try in the app, so the app path matters as much as
the library.

## Owned paths

- `crates/chipwise-ops-prismatic/src/{facing,trace}*`, the crate's `lib.rs`
  and `Cargo.toml`, its `tests/` and `tests/fixtures/`.
- In `crates/chipwise-cam`: a new adapter module under `src/engine/` (for
  example `src/engine/facing.rs`), the one registration line in
  `NextRegistry::production()`, and the `Cargo.toml` dependency lines. Keep
  every other edit in `chipwise-cam` to the smallest hook needed.
- Lab case registration for the new coupons, if the Lab lists cases from a
  registry you can add to without editing shared workbench code. If it needs
  shared code, stop and report what is missing.
- `cam/acceptance/metrics/facing/` and `.../trace/` baseline files.
- This brief.

Do not edit `crates/chipwise-camcore`, `crates/chipwise-geom`,
`crates/chipwise-contact`, `crates/chipwise-stockview`, `crates/chipwise-post`,
`crates/chipwise-kinematics`, `crates/chipwise-gate*` or `scripts/`. WP-14c
(arcs and curve passes), WP-14d (selection, containment, avoid) and chart
unification are editing those right now. If you need something they do not
provide, write the gap in a `## Upstream gaps` section at the end of this
brief (what, why, smallest API that would do) and work around it inside your
own files, or skip that sub-case with an ignored test that names the gap.
Strategies never depend on each other or on app crates; `chipwise-camcheck` is
allowed as a dev-dependency only. Run `python3 scripts/check_crate_layers.py`.

## Facing

Algorithm, per plan 6.1: parallel rows (zigzag or one-way) on a chart over
the stock silhouette, at one or more levels from the stock top down to the
programmed floor, with overhang and lead-off. Use camcore's existing
`ParallelLines` pattern, `PlaneChart`, the pipeline and `StandardLinker`
where they fit; port only what camlib's `cam/vendor/camlib/src/facing.rs`
does that they do not (with the MIT attribution header from conventions).

Requirements:

1. **Inputs.** Chart (any `&dyn Chart`; facing uses `PlaneChart` whose
   normal is the tool axis), floor level, stepdown, stepover (mm, also as a
   fraction of tool diameter in the app), pass angle, zigzag or one-way, cut
   direction (climb or conventional for one-way), overhang past the
   silhouette, lead-off length, optional finishing pass depth. Validate all of
   them and return typed `PlanError`s with location, never panic.
2. **Region.** The stock section at each level, projected to the chart, is
   the region. Get it from the incoming `StockView` (so a facing after an
   earlier operation faces what is really there), falling back to the blank.
   Grow it by the overhang so the whole silhouette is cleared by the tool
   flank, not just the centre.
3. **Entry from air.** Every cutting row must start outside the stock
   silhouette at its level by at least the tool radius plus a clearance, and
   end past it by the lead-off. Use geom2d's open-edge classification
   (`plane2d::classify_open_edges`) and leads (`plane2d::lead_at`) rather than
   ad hoc offsets where they apply. When a row cannot start in air (stock
   meets a fixture or a part wall that rises above the level along the row),
   that row's entry side is closed: start from the other end if that is open,
   otherwise refuse with a machinist-readable error that names the row and
   location. No plunge into stock, ever.
4. **Part protection.** Facing must not cut the part. If the part rises
   above the facing floor inside the region, either limit the floor to the
   part top within tolerance or refuse; say which in the docs and test it.
   The pipeline's contact and gouge checks are the authority.
5. **Levels.** Even stepdowns from the stock top to the floor, last pass at
   the floor exactly; optional finishing pass. One level when the stock top is
   within one stepdown of the floor.
6. **Generality.** No orientation special cases. The strategy takes the
   chart and tool axis as inputs. Test it at Z-up and at a compound tilt
   (for example 25 degrees about X then 40 about Z) on the same coupon, and
   show the part-frame results match to tolerance. On the cylinder chart,
   facing a bar down to a smaller diameter (rows along the bar axis at radial
   levels) is the sensible case: support it if it falls out of the same code
   with a different chart; if it needs special code, leave an ignored test and
   explain in Upstream gaps instead of special-casing.

## Trace

Tool centre follows a curve on a chart at a depth (plan 6.1). Build on
camcore's `TraceCurve`. Requirements: multiple stepdowns to a final depth,
open and closed curves, ordering by the linker, the same code on the plane
chart at Z-up, at a tilt, and on the cylinder chart across the seam. If the
app exposes a user-facing trace or engrave operation kind, register it too;
if not, do not invent one (the library strategy and coupons are enough).

## Oracle tests (D9)

Use `chipwise-camcheck` coupons and the standard gates (valid path, lowering,
zero gouge beyond tolerance, zero collisions, zero rapids through stock,
leftover on the target inside tolerance plus two spacings, deterministic
bytes). Fast tier under the time budget in conventions; slow cases
`#[ignore]`.

- Facing: top face flat within tolerance at the programmed height on a block
  coupon; same at the compound tilt with identical part-frame result; every
  cutting row's first cut sample lies outside the incoming silhouette by at
  least the tool radius; multi-level case reaches the floor in the stated
  number of levels; a facing after a prior operation uses the committed
  stock, not the blank; a coupon with a boss above the floor is not gouged.
- Trace: path length and depth exact on an analytic coupon (line, arc,
  closed rectangle); same on a tilted plane; the seam-crossing cylinder trace.
- Mutations that must fail at the expected gate: drop one facing row
  (leftover), stepover larger than the diameter (leftover), start a row inside
  the silhouette (air-entry check), floor one stepdown too high (flatness),
  reversed trace depth sign (depth).
- Metrics baseline committed under `cam/acceptance/metrics/{facing,trace}/`.

## App adapter

The camlib engine is gone from main: `NextRegistry` is now the only planner.
A strategy supplies a camcore `OpInput`; the app plans it through
`chipwise_gate::chain::plan_and_link`, then lowers and posts in
`crates/chipwise-cam/src/chain.rs` (shared inputs in `src/engine/environment.rs`).
Implement `NextPlanner` for `facing` in a new `src/engine/` module and
register it with the one line in `NextRegistry::production()`. Use
`registered_operations_contribute_canonical_toolpaths_in_job_order` in
`src/engine/tests.rs` (the stand-in strategy on the bracket covering
toolpaths, simulation, post decode and setup sheet) as the template.

Map the existing facing operation fields from `operation_catalog()`
(stepdown, stepover, floor, pattern, pass angle, cut direction, tool) and the
setup's mount (`setup_mount`, the setup rotation) to the strategy inputs. Use
the setup's tool axis, not a hard-coded Z, so a bottom or side setup faces the
right way. The adapter returns a planned operation or a typed `NextPlanError`
with the stage and location. Note that `ProgramGeometry` currently starts
every operation from the authored blank; do not change that here, but make
the strategy take a `StockView` so it uses committed stock once the app
supplies it.

End-to-end check: for each sample part in `cam/samples/` (bracket, manifold,
mold), plan a job with its facing operation through the app exactly as the
stand-in test does (toolpath, simulation, posted program decode, setup
sheet), and assert: valid toolpath, rows enter from air, lowest cut at the
floor, the simulated top face is flat at the floor within tolerance, no
gouge, no collision. Add it as a test in `chipwise-cam` (ignored if slow).
Report plan times. Also write a small script or test helper that saves the
planned job for each sample so the reviewer can open it in the workbench.

## Process

Branch from `origin/main`. Commit in reviewable steps (strategy and coupons,
then app adapter). Run focused tests and
`nix develop -c scripts/check.sh --fast` while iterating, with
`CARGO_BUILD_JOBS=8` and your own `CARGO_TARGET_DIR`. Do not run the full
suite; the reviewer does. Do not push. Finish with a short report: what
passes, plan times, measured numbers against thresholds, mutations and where
they failed, and any Upstream gaps.
