# Brief: moving machine bodies in collision checking

Branch `wp-machine-bodies`, based on main. Read `cam-library-plan.md`
(reposition expansion, machine families, clearance sections) and
`codex-wp30.md` (Status, Upstream gaps) first.

## Goal

Collision checking uses the machine's own bodies (table, trunnion, rotary
platters, head, spindle housing) and moves them with the kinematic chain,
instead of checking only tool assembly, part, stock and fixtures. Machines
must be pluggable: a user defines a new machine entirely in its profile
data, with no code changes. Everything keeps working when a profile has no
bodies.

## Requirements

1. **Profile schema.** Promote the display-only `lab_bodies` into a
   collision body list on the machine profile (keep reading `lab_bodies`
   for compatibility or migrate the shipped profiles; say which). Each body
   attaches to a chain link: fixed frame, a linear axis (X/Y/Z, so a moving
   table or head travels with it) or a named rotary (follows that stage and
   its outer stages, as the lab already does). Geometry: primitives (box,
   cylinder, and whatever else is cheap) and a mesh reference (STL and/or
   STEP via the existing importer) resolved relative to the profile, with
   units and a per-body clearance margin. Validate on load with typed
   errors (unknown mount, bad mesh, degenerate size). Document the schema
   in the kinematics README with one worked example.
2. **Checks.** Using the full chain at each pose, sweep the moving bodies
   against the fixed ones and against each other where they can meet: tool
   assembly (holder, spindle nose, head bodies) vs table-side bodies plus
   part, stock and fixtures carried on the table. Apply in (a) reposition
   expansion (raise the retract until clear or refuse with location and
   body names), (b) lowering/linking of rotary motion, and (c) posted
   replay / camcheck so a program that drives the head into the trunnion
   is reported as a collision naming both bodies. Reuse `chipwise-contact`
   clearance; broad-phase per body; keep cost proportional (skip when the
   profile has no bodies; certify pure-linear moves cheaply where body
   poses are rigidly related). Exclude rigidly connected pairs.
3. **Examples.** Ship one generic example per family (xyz, xyza-table,
   xyzac-table-table, xyzbc-head-table, xyzbc-head-head) with plausible
   schematic bodies; the lab view displays the same collision bodies.
   Keep `xyzac-tight` consistent.
4. **Tests.** Oracles: a trunnion that collides with the spindle nose at a
   steep A when the retract is too low (reposition raises it, or refuses);
   a head-head machine whose head housing hits a tall fixture; a profile
   with a mesh body loaded from file; a profile with no bodies behaves as
   before (identical paths on existing samples). Mutations: drop the chain
   transform (body checked at zero pose) and the oracle fails; a wrong
   mount name is a typed load error.
5. **Cost.** Report body-check time in the opt-in timings. Any wall-clock
   assertion must be report-only unless `CHIPWISE_ENFORCE_PLAN_BUDGET=1`.
   Existing sample plan times must not regress noticeably when bodies are
   present.

## Process

Worktree here, `robo-git commit` in reviewable steps, `CARGO_BUILD_JOBS=8`,
`CARGO_TARGET_DIR=$PWD/target`, focused tests and `scripts/check.sh --fast`
(another check may be running; that is fine). Do not push. Append
`## Status` (what changed, shared-crate changes, measured costs) and
`## Upstream gaps`.

## Status

Machine profiles now define named collision solids as boxes, cylinders, or
profile-relative STL files. Schema validation reports typed errors for bad
mounts, geometry, and exclusions. All six generic profiles migrated from
`lab_bodies`; the two AC profiles share the same schematic geometry.
Workbench reads local profiles from `CHIPWISE_MACHINE_PROFILES`, and camcheck
accepts a profile path on `--machine`. The Lab renders the validated meshes
with the same joint attachments. [Profile schema and example](../../../crates/chipwise-kinematics/README.md).

`chipwise-kinematics` evaluates the actual TCP commands. It checks machine
bodies against other links, the tool assembly, and carried obstacles.
Reposition expansion retries with higher retracts before reporting a
localized failure. The sweep skips rigid pairs and uses per-pair bounds for
relative translation and rotary travel before refining an interval. It
refuses when the subdivision budget leaves clearance unresolved. Profiles
without bodies bypass the machine sweep.

`chipwise-contact` provides the prepared mesh and assembly clearance queries
used by lowering and replay. Its workspace rank now places it below
kinematics. The camcore clearance adapter supplies the active assembly and
obstacles. Posted camcheck independently sweeps decoded commands and reports
the blocking pair, operation, physical NC line, and part-frame location.

The steep-A oracle hits the spindle nose at the low retract. Lowering raises
the retract or refuses with the trunnion name under a restricted lift. The
zero-pose mutation misses that collision. The head-head oracle needs both
rotaries to bring the housing into the fixture. The pure XYZ oracle catches a
collision between clear endpoints. The file-profile oracle loads an inch STL
and the posted pocket and sphere samples produce identical TCP paths when
the clear bodies are removed. The indexed bracket produced byte-identical
NC with both profile variants. The Lab browser checks passed for the helical
groove, pocket box, and turbine blade.

### Cost

`CHIPWISE_CAM_TIMINGS=1` reports aggregate machine-body query time per
lowering or replay. The indexed bracket Workbench run used 0.35–0.61 ms per
machine sweep. It posted 4,560 bytes and passed replay with zero measured
collisions, gouge, and rapids through stock. A four-flat run spent 4.07 ms in
lowering body queries and 3.96 ms in posted body queries against 3,575 ms to
plan and commit stock. Fixed XYZ coupon checks took roughly 0.2–2.1 ms per
program. The AC coupon checks with wider stands took roughly 24–71 ms in
the concurrent test run. These are wall-clock observations. Budget
enforcement in the sample tests remains opt-in.

The STEP facing-plan benchmark measured the following warm planning times
against matched XYZ profiles while other builds were running. The facing
benchmark measures canonical planning. The indexed bracket above also
exercises lowering, posting, and replay.

| Sample | Without bodies | With bodies |
| --- | ---: | ---: |
| Bracket | 100.5 ms | 105.8 ms |
| Manifold | 135.8 ms | 98.4 ms |
| Mold | 120.4 ms | 80.7 ms |

Use `CHIPWISE_SAMPLE_MACHINE` with the ignored `sample_stock_plan_timings`
or `indexed_bracket_workbench_job` test to reproduce the comparisons.
Load a matching bodyless profile under a distinct name through
`CHIPWISE_MACHINE_PROFILES`.

## Upstream gaps

- Posted machine-body replay checks against the initial blank as an envelope
  for the remaining stock. Indexed lowering uses the available
  operation-boundary snapshots. Exact machine-body checks against evolving
  replay stock would avoid conservative refusals in already cleared space.
- Collision fidelity depends on the authored body envelopes, setup mounting,
  gauge lengths, and work datum. The bundled geometry is schematic. Live
  geometry calibration, controller blending, and tool-change motion remain
  outside the software replay.
