# Brief: trim 2.5D cutting around keep-outs and clamps

## Problem

A keep-out zone or clamp that touches the part makes facing and outside
profile refuse the whole operation with "A cutting chord could not be
certified clear." (`crates/chipwise-camcore/src/pipeline/resolve.rs`), so the
posted program is empty. Collision avoidance should be general and driven by
the setup's fixturing, not a per-strategy refusal.

## Goal

For the 2.5D strategies (facing, outside/inside profile/contour, pocket,
adaptive/clearing, chamfer, and any other planar strategy that shares the
resolve pipeline):

1. Trim cutting moves so the tool (radius plus configured clearance, and the
   holder/shank where the existing collision model covers it) stays outside
   every keep-out and clamp body in the setup. Prefer one general mechanism in
   the shared pipeline (there is already a `collision::trims(job)` /
   `SplitReason::Avoid` path; find out why facing and outside profile do not
   reach it, and generalize it) over per-strategy code.
2. Relink the surviving pieces with the existing linker: retract/lead out,
   rapid or stay-down links that are themselves swept clear of fixtures, lead
   back in. Links must never pass through a keep-out or clamp.
3. Report the material left behind as leftover (readiness/setup sheet and the
   simulator/acceptance reports), naming the zone that caused it, instead of
   refusing. Refuse only when nothing cuttable remains or the trimmed program
   cannot be certified (state why).
4. Keep existing behaviour where no fixture interferes: unchanged toolpaths
   and acceptance baselines.

## Repro / acceptance

- UI smoke K1: an 18x16 keep-out on the Bracket corner. Facing and outside
  profile must post non-empty programs that avoid the zone.
- The default clamp in `cam/web-next/tests/g2-workflow.mjs`.
- Add engine tests: keep-out overlapping the part edge for facing, outside
  profile and pocket; clamp touching the part; a zone covering the whole op
  (clean refusal); assert posted moves stay outside zone + radius + clearance,
  links swept clear, and leftover reported with the zone id.
- Simulator/decoder replay of the posted program shows no fixture collision
  and no gouge.

## Constraints

- Focused tests plus `nix develop ~/src/github.com/gardnervickers/chipwise -c
  scripts/check.sh --fast`; never the full suite. Wall-clock asserts only under
  `CHIPWISE_ENFORCE_PLAN_BUDGET=1`.
- Commit in logical commits on this branch with `robo-git commit` (plain
  `git commit` cannot write objects here). Do not push.

Finish with a `## Status` section in this brief: what passes, the K1 and
clamp results, leftover reporting, open gaps.

## Status

- The shared setup planner enables fixture trimming for fixed-axis planar
  passes. The resolver uses the fixture clearance and the modeled cutter,
  shank, and holder.
  The linker sweeps the new approaches, retracts, and transfers. When
  normal entry with a flat cutter fails, it can try a checked 8° ramp
  along the surviving cut.
  Full coverage produces a clearance refusal that names the fixture.
  Direct resolver callers retain the default collision behavior and can
  opt in with `PlanOptions::for_setup()`. Explicit tilt and lift policies
  keep their recovery order.
- In the native Bracket Workbench, the 18 × 16 mm K1 corner keep-out
  generated facing and outside-profile paths and a checked post with 248
  motion commands. The default G2 clamp C1 generated both paths and 177
  posted motion commands. The same clamp at Y = −7.5 mm generated both
  paths and 181 commands. The simulator reported zero collisions and
  zero gouge for all three runs.
- Readiness, setup sheets, simulator verification, and acceptance reports
  identify the fixtures that removed cutting motion. Residual stock volume
  remains a setup-wide replay measurement.
- A Bracket comparison with and without a distant keep-out produced
  identical canonical programs and no fixture leftovers.
- The focused engine regressions cover posted replay for Bracket facing
  and outside profiling, a touching clamp, and a planar pocket. The
  pocket test also sweeps the posted links and cuts at 0.25 mm of
  configured fixture clearance. The full-cover and setup-sheet
  regressions cover named refusal and leftover reporting.
- `nix develop ~/src/github.com/gardnervickers/chipwise -c scripts/check.sh --fast`
  passed with four concurrent Rust tests. All 13 fast acceptance cases
  passed, with zero failing baseline changes.
- The Workbench uses its existing fixture geometry and clearance defaults.
  The shared planning API accepts nonzero fixture clearance. Motion
  with varying tool axes retains its existing collision handling.
  Contact-projected paths still need certified cutting chords before
  fixture trimming can retain them.
