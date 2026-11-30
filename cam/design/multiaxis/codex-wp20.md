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

## Status

Seven facing and four trace tests pass, including their fine-pitch posted
replays. The radial-facing test is ignored for the gap below. Four app
engine tests, five app integration tests and all three sample cases pass.
The crate-layer checker and changed-file formatting passed. The requested
`scripts/check.sh --fast` stopped at the server assertion that expects
`/api/next/kinds` to be empty. It returned `["facing"]` and the other 24
server unit tests passed. The independent fast camcheck run and baseline
diff passed with zero failing changes. The frozen feeds fixture check passed.
The separate Python run had 2,069 passes and three 0.2 s protocol timeouts
in the unchanged native feeds tests. Focused reruns reported timeouts on
different cases in the same test file.

The strategy tests emit fast and fine-pitch reports. Their compact baselines
are in `cam/acceptance/metrics/facing/` and `cam/acceptance/metrics/trace/`.

Facing clips parallel rows to grown stock sections and preserves the exact
chart level through the shared clearance pipeline. It refuses a floor below
retained geometry in the facing region. The block coupon cuts 12 rows at
0.54, 0.27 and 0.00 mm. It checks the optional finish depth, rejects an unsafe
floor at a raised boss, reverses a row when a fixture closes its preferred
approach, and reports the row and location when neither end works. The
committed-stock coupon goes from three levels on the blank to one on the
snapshot and removes the remaining material. The compound tilt coupon rotates
the same retained block and cylindrical blank by 25° about X and 40° about Z.
The row endpoints agree in a common frame within 0.010 mm, and both mountings
pass posted replay.

The facing block starts every row at least 0.920 mm from the silhouette
against a 0.900 mm requirement (0.500 mm radius plus 0.400 mm clearance).
The fast and fine-pitch replays have zero gouge, collisions, rapids through
stock and leftover on the named top face. Top-height error is 0.000 mm
against 0.010 mm. The leftover limits are 0.090 mm at 0.040 mm pitch and
0.050 mm at 0.020 mm pitch. Canonical and posted bytes match across plans
made with one and four Rayon threads. Block planning took 26.7 ms in the
fast run and 20.5 ms in the fine run. The upright and compound-tilt cylinder
blank runs took 41.1 and 79.6 ms.

Trace passes the open line and arc and the closed rectangle at Z-up and
compound tilt, and the rotary trace crosses two seams on the X-axis
helical-groove coupon. Both trace levels are within 0.00000001 mm of depth.
The planar line and rectangle agree in length to 0.00000001 mm. Arc length
error is at most 0.007325 mm against 0.010 mm, and the cylinder's errors are
0.032057 and 0.045402 mm against 0.050 mm. Rotary winding is 712.8°.
Gouge, collisions and rapids through stock are zero. Planar target leftover
is zero against 0.170 mm at fast pitch and 0.110 mm at fine pitch. The
rotary target leftover is 0.026974 mm against 0.410 mm at fast pitch and
0.030631 mm against 0.250 mm at fine pitch. The canonical and posted bytes
match across thread counts.

| Trace case | Fast plan (ms) | Fine plan (ms) | Posted bytes |
| --- | ---: | ---: | ---: |
| Line, upright / tilted | 9.4 / 20.0 | 12.9 / 17.1 | 303 / 305 |
| Arc, upright / tilted | 25.4 / 63.7 | 49.0 / 34.0 | 1729 / 1731 |
| Rectangle, upright / tilted | 14.4 / 23.1 | 33.5 / 19.9 | 449 / 451 |
| Cylinder seam | 2490.3 | 2643.0 | 6862 |

| Mutation | Expected gate | Fast finding |
| --- | --- | --- |
| Drop the middle facing row | Top leftover | 0.237838 mm against 0.090 mm, near the centre row |
| Double the effective final stepover to exceed tool diameter | Top leftover | 0.237838 mm against 0.090 mm, in an uncovered strip |
| Start a facing row inside the silhouette | Air entry | One invalid start against zero, span 5 item 1 at (0.20, −0.44, 0.54) mm |
| Raise the facing floor one stepdown | Flatness | 0.280 mm against 0.010 mm |
| Flip the trace depth sign | Final depth | 1.200 mm error at (2.90, 0.00, 1.20) mm against 0.00000001 mm |

The app's production registry plans facing in the setup frame. The bottom
mount regression checks the reversed tool axis. Facing accepts an authored
stepover fraction and resolves it to millimetres using the selected tool
before the feeds calculation. An authored millimetre value takes precedence.
Trace is available through the library. The three sample jobs pass canonical
validation, posted decode, simulated top height and setup-sheet checks.
All three saved jobs reopened through the Workbench restore API and produced
the facing preview and a one-operation setup sheet. At 0.250 mm replay
spacing, each has 0.000 mm floor error, flatness error and gouge against the
0.100 mm job tolerance, and zero collisions and rapids through stock. Each
starts at least 13.100 mm from the blank silhouette with a 12.500 mm radius.

| Sample | Warm plan (ms) | Cold plan (ms) | Rows | Posted bytes |
| --- | ---: | ---: | ---: | ---: |
| Bracket | 652.9 | 697.8 | 9 | 1373 |
| Manifold | 575.4 | 549.5 | 8 | 1297 |
| Mold | 1022.5 | 1531.2 | 9 | 1373 |

The 2.5D planning target is 1,000 ms. The mold exceeded it on this run.
Warm timings use the same planner after target recognition. Cold timings use
a new planner. Both exclude STEP analysis, posting and replay. The sample
replay test is ignored by default. To regenerate the workbench jobs from the
repository root:

```sh
CHIPWISE_WP20_JOBS=/tmp/chipwise-wp20-jobs CARGO_BUILD_JOBS=8 \
  CARGO_TARGET_DIR=/home/gvickers/src/github.com/gardnervickers/chipwise-wt/wp20/target \
  nix develop /home/gvickers/src/github.com/gardnervickers/chipwise -c \
  cargo test -p chipwise-cam --profile ci --lib production_facing_samples -- --ignored --nocapture
```

## Upstream gaps

- **Radial facing.** The ignored bar coupon needs a shared chart-level stock
  section with a periodic region that preserves axial openings and identifies
  the seam as an interior adjacency. Stockview's cylinder section uses a
  different chart type and emits winding loops. The raster and geom2d leads
  consume a finite filled planar region. A shared level-section adapter and
  periodic raster clipping would let the existing row strategy handle the
  cylinder without inventing false open edges at the seam.
- **Curve preservation.** WP-14c needs a pass form for exact chart curves at
  a fixed tip level, with a tessellation bound carried through to canonical
  tolerance accounting. Trace supplies sampled tip poses at the authored
  depth today and certifies the chord error within its tessellation budget.
- **Approach selection.** Facing screens projected obstacles with cutter
  radius before the shared pipeline checks the full assembly. Let a pattern
  query the assembly and clearance scene, or let the linker retry a
  reversible row after a failed approach. That would admit rows where the
  preferred end clears the cutter and the opposite end clears the holder.
- **Trace linking.** An air-starting tilted rectangle exposed a minimum-lift
  transfer shorter than canonical continuity tolerance. The fixture extends
  the start into open air. The linker can omit such sub-tolerance transfer
  chords using the same tolerance as its full-retract path.
- **App error and stock handoff.** The shared gate wraps its typed
  `PlanError` in stage and display text. Preserve the typed source so the
  app can populate separate location and substage fields. The app also needs
  to supply each previous operation's committed stock snapshot in
  `ProgramGeometry` to enable rest facing in a job.
- **Lab.** The live registry enumerates camcheck's built-in coupons, and
  camcheck cannot depend on strategy crates. A case provider registered by
  an app-tier consumer would let the Lab and baseline CLI discover these
  strategy-driven coupons without inverting the crate layers.
- **Server acceptance expectations.** Seven existing server tests still
  assume the production registry is empty. They cover the kind list,
  workholding scope, empty previews, the setup sheet, CLI posting and job
  restore, including cached verification. Their empty-case fixtures need to
  disable facing or use an explicit empty registry.
