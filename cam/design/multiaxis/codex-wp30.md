# WP-30 brief: indexed 3+1 and 3+2 orchestration

Read `cam/design/multiaxis/cam-library-plan.md` sections 4 (capability tiers:
"Indexed 3+1" and "Indexed 3+2" rows), 5.3 (`Reposition`), 5.4 (lowering,
especially reposition expansion), 5.9 (linker), 6.3 ("Indexed 3+1" row and
its oracle), 7 (L7 metamorphic tests), the generality gate, the WP-30 row,
milestone M3, and the open question on the default `Reposition` policy, plus
`cam/design/multiaxis/conventions.md`, `crates/chipwise-gate/README.md` and
its two-A-angle slice. Read the WP-20, WP-21 and WP-26 briefs and status
sections for how the existing strategies are registered in the app. This
brief narrows them.

## Goal

Every existing fixed-axis strategy (facing, trace, contour with pass 3
roughing, parallel and waterline finishing) runs at an indexed orientation on
the 4-axis (`xyza-table`) and 5-axis (`xyzac-table-table` and the other
5-axis test profiles) machines, in one setup with shared stock, with checked
`Reposition` moves between orientations, posted and verified end to end.
Indexing is not a strategy: it is the framework choosing a `Fixed(u)` axis
and chart for an operation, inserting repositions, and carrying stock
across. No strategy gets indexed-specific code.

## Owned paths

- `crates/chipwise-ops-rotary/src/indexed*` (orchestration: orientation per
  operation, admissibility against the machine's reachable set, reposition
  policy, stock hand-off), its `lib.rs`, `Cargo.toml`, tests and fixtures.
- `crates/chipwise-cam`: the smallest model and adapter changes to let a
  setup on a rotary machine give each operation an orientation (for example
  an `orientation` on the operation: A angle on a 4-axis table, A/C or a
  tool-axis vector on 5-axis, or "face normal of a selected face", resolved
  to an admissible axis), the chain changes to plan each operation in its
  rotated chart and frame, and the reposition between operations whose
  orientation differs. The strategy adapters must keep taking their chart
  and axis from the resolved setup frame, which now includes the index.
- Workbench: a minimal orientation control for operations in a rotary setup,
  only if the server mapping is simple; otherwise expose it in the job file
  and the API and list the UI as a follow-up.
- Vise-on-rotary fixture model for the sweep check (the plan's "vise-on-rotary
  fixture model"): fixture meshes that rotate with the table in lowering and
  the reposition sweep.
- Baselines under `cam/acceptance/metrics/indexed/`, and this brief.

Avoid camcore, contact and kinematics changes except small additive ones
the gate slices prove necessary; other threads are editing camcore. If
lowering's reposition expansion lacks something (fixture bodies moving with
the table, retract policy), add it additively and list it in the status.

## Requirements

1. **Orientation.** Per operation, resolved to a unit tool axis in the part
   frame, projected onto the machine's admissible set (`Single`,
   `GreatCircle`, `Cone`) with a typed refusal when it is not reachable.
   Choose the rotary solution (two on a 5-axis machine) with the least travel
   from the previous operation and within limits.
2. **Frame.** Each operation plans on a chart whose normal is that axis,
   with the setup's origin and stock carried into the rotated frame. Strategy
   output in part frame coordinates is unchanged by indexing apart from the
   axis.
3. **Shared stock.** The in-process stock after one orientation is the
   incoming stock for the next, so a contour at A=90 sees the facing done at
   A=0.
4. **Reposition.** Between operations (and between passes of one operation
   if they differ in axis) the linker or orchestrator emits `Reposition`
   spans; lowering expands them into retract, turn, approach, sweeping the
   moving bodies (part, stock, fixture on the table) against the fixed ones
   (spindle, holder) and raising the retract until clear, or refusing with
   the location. State the default retract policy per machine family.
5. **Post.** Rotary words at each index, TCP handling as the post already
   does, arcs posted as G2/G3 when the indexed plane is a controller plane
   (on 3+1 with A only the XY plane is not, unless the post uses a rotated
   work plane, which is T2; then arcs linearize within tolerance; say which).
   Wear compensation from WP-21b is refused at a non-trivial index unless a
   rotated work plane is active.
6. **Plan-time gate.** Record and assert plan time for the indexed sample
   jobs (budget: at most 250 ms warm per operation on the samples, same as
   contour; report total job time too).

## Oracle tests

- The study's four-flat block on `xyza-table`: facing and a contour on each
  of four faces (A = 0, 90, 180, 270) in one setup; features at analytic
  positions; returning to A=0 preserves earlier cuts; a 45 degree orientation
  works; a vise jaw placed in the reposition sweep makes lowering fail at the
  reposition with the location.
- A 3+2 housing on a 5-axis profile: contour and facing on an angled face
  (compound angle), parallel finishing on a tilted surface.
- Metamorphic (L7): the same operation at A=37 degrees and as plain 3-axis on
  a pre-rotated part give the same part-frame removal within tolerance; a
  5-axis machine with a `Fixed` Z axis equals the 3-axis result byte for byte
  where the post allows.
- Every registered strategy (facing, trace, contour, parallel, waterline) at
  one non-trivial index on both machine families passes the standard gates
  from the posted program.
- Deterministic bytes across thread counts.
- Mutations: wrong rotary sign (features land on the wrong face), dropped
  reposition (collision or continuity failure), stock not carried across
  (air-cutting or leftover gate).

## App end to end

At least one sample job (bracket or manifold) on a 4-axis machine profile
with operations on two orientations planned, simulated, posted and with a
setup sheet that lists the indexes. Save the job for the reviewer (env var
for the output directory, as earlier packages did).

## Process

Branch from the current worktree branch. Commit with `robo-git commit` in
reviewable steps (orchestration and coupons, app). Run focused tests and
`nix develop /home/gvickers/src/github.com/gardnervickers/chipwise -c
scripts/check.sh --fast` with `CARGO_BUILD_JOBS=8` and
`CARGO_TARGET_DIR=$PWD/target`. Do not run the full suite; do not push.
Finish with a `## Status` section: what passes, plan times, measured
numbers, mutations, and upstream gaps.

## Status

The fixed-axis adapters plan in the resolved operation chart. The chart uses
the setup origin, projects its X direction into the indexed plane, and keeps
the physical setup mount for lowering and fixtures. Rotary requests and
part-frame vectors resolve through the machine's admissible set. The resolver
selects the legal joint solution with the least sum of absolute rotary
travel from the preceding planned operation. Lowering uses that selection for
the entire operation. The job passes the committed part-frame stock into
the next plan and uses that incoming stock for its reposition checks.
The Workbench and job API author the index. Setup sheets list the selected
unwrapped rotary words.

The single-table default retracts to a cylinder about the mounted rotary
pivot, 2 mm beyond the blank. Dual-table, head/table, and head/head profiles
use a sphere 2 mm beyond the blank's bounding radius. The tool retracts on
the outgoing axis, turns at a fixed carriage position sampled with at most
2.5° total angular travel per TCP chord, and approaches on the new axis.
Lowering certifies the actual TCP chords against part, incoming stock,
and workholding meshes. The vise and jaws are in the part frame, so they
move with the table during the sweep relative to the active tool, holder,
and modeled spindle nose. It raises the clearance on failed attempts,
then reports the blocked part-frame location. The test profiles supply a
synthetic spindle-nose envelope.

Both TCP posts use their existing controller planes in the programmed
frame. Principal-plane arcs can remain G2/G3. Oblique arcs are chorded
within the tessellation share. Indexed wear requires a rotated work plane.
The existing TCP post also refuses wear on a rotary machine at a neutral
index.

### Evidence

All five fixed-axis strategies passed posted replay on `xyza-table`,
`xyzac-table-table`, `xyzac-tight`, `xyzbc-head-table`, and
`xyzbc-head-head`. The four-flat sample used A0, A90, A180, A270,
and a return to A360. It removed 14.710 mm³ with zero measured gouge,
collisions, and scoped leftover, and retained all 148 arcs. The compound
housing removed 2.033 mm³
with 0.0166 mm maximum gouge and zero collisions. Its maximum scoped
leftover after parallel finishing was 0.01771 mm. One- and four-thread
planning posted identical bytes. The A37 replay agreed with the pre-rotated
XYZ coupon. The Fixed-Z comparison exercised the cutting blocks shared
by the TCP and XYZ posts.

| Coupon | Operation plan range | Total plan including stock commits |
| --- | ---: | ---: |
| Four-flat | 0.57–338.00 ms | 1,975.26 ms |
| Compound housing, four Rayon threads | 3.28–226.67 ms | 364.81 ms |
| Isolated strategy and profile matrix | 2.18–214.74 ms | One operation per case |

The coupon figures are single-run measurements. Several four-flat
operations exceeded 250 ms in that run. The Workbench bracket checks the
warm sample budget with target recognition warm, operation generation
forced, and `CHIPWISE_ENFORCE_PLAN_BUDGET=1`.

The reversed A sign left 0.30822 mm on a target against a 0.225 mm limit.
The dropped reposition failed the posted continuity readback. Resetting the
stock after the first index increased cutting travel from 51.355 mm to
57.855 mm. The projecting vise jaw forced a higher retract under the
default policy. With restricted lift, the sweep was blocked at
`[-2.55, 17.996419, 35.422551]` mm.

The Workbench bracket restored, planned, simulated and posted A0 and A90
in one setup. The 4,560-byte NC passed replay at 0.5 mm pitch with zero
measured gouge, collisions, rapids through stock, and scoped leftover on
the top and back faces. The setup sheet reported both indexes. The
enforced run measured warm operation medians of 8.60 and 100.72 ms
against 250 ms per operation. Cold operation times were 9.90 and
149.95 ms. The median warm restore-to-plan wall time was 655 ms,
including stock commit and app overhead. The
[indexed metrics](../../acceptance/metrics/indexed/) record the sample
and coupon results.

Generate the reviewer job and its NC, setup sheet, and metrics from the
worktree.

```sh
CHIPWISE_ENFORCE_PLAN_BUDGET=1 RAYON_NUM_THREADS=8 CHIPWISE_WP30_JOBS=/tmp/chipwise-wp30-jobs \
  CARGO_BUILD_JOBS=8 CARGO_TARGET_DIR="$PWD/target" \
  nix develop /home/gvickers/src/github.com/gardnervickers/chipwise -c \
  cargo test --profile ci -p chipwise-cam-server --lib indexed_bracket_workbench_job \
  -- --ignored --nocapture
```

### Upstream gaps

- Rotated work-plane posting remains T2. Workbench tool changes use the
  controller's tool-change behavior, and the sweep geometry covers the active
  tool assembly and mounted workholding during programmed motion.
- Absolute linear travel depends on a measured work offset and gauge length
  in kinematics. Workbench jobs currently provide the controller offset ID.
  With unknown starting joints, the first posted index is a setup
  precondition.
- The spindle envelope covers the modeled nose. Additional physical machine
  bodies and measured installed fixtures require calibrated profile geometry.
  The evidence here is from software replay.
- Indexed STEP target recognition supports an enclosing outside section.
  Other contours can use explicitly authored loops in the indexed chart.
  Shared selected-face support for the surface finish adapters remains
  a camcore follow-up.

## Timing asserts (added by the reviewer)

Wall-clock budgets flake in the parallel full suite. Always print measured
plan times, but enforce budgets only when `CHIPWISE_ENFORCE_PLAN_BUDGET=1`
is set, as `crates/chipwise-cam/src/engine/contour/tests.rs` on the
`wp21-wear` branch does (`enforce_plan_budget()`).
