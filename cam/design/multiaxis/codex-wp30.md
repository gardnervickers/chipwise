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
