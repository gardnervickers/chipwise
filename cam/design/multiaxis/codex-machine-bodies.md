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
