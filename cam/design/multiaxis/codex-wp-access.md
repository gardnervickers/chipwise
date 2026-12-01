# Brief: accessibility maps, accessible tool orientation and automatic 3+2

Source: research doc "Bleeding-edge CAM techniques for Chipwise", pick #3:
"Accessibility maps with certified bounds, then graph-search orientation and
auto 3+2. Upgrades our T1 hemisphere sampling; matches what ModuleWorks
shipped in 2026.08; fits our certified-clearance style." Plan references:
`cam/design/multiaxis/cam-library-plan.md` §3.5 (accessibility, Morishige and
Takeuchi 1997, Jun, Cha and Lee 2003, Chen et al. 2019, Plakhotnik and
Lauwers 2014 graph search), the "Accessibility at a point" row (T1 samples,
T2 accelerated map), the axis-policy/admissible-set section (search "Axis
policies in T1", "Admissible sets"), §6.4 tilted finishing, the "Automatic
3+2 roughing with orientation search" T2 row, and 8/8A rules. Also read
`conventions.md`.

Read the code first: `crates/chipwise-contact/src/clearance/{access,scene,
pose_query,narrow}.rs` and README (today's `accessibility()` and
`hemisphere()`, certified `min_margin`, batch queries, pruning);
`crates/chipwise-camcore` axis policies, `MachineAdmissible`, collision
avoidance by tilt, smoothing, plan-time counters; `crates/chipwise-ops-rotary
/src/indexed.rs` (`Orientation`, `Index`, `resolve`, `connect`);
`crates/chipwise-kinematics` (profiles, `Admissible`, rotary limits, winding);
`crates/chipwise-part-insight/src/setup.rs` (existing heuristic setup score);
the gate and camcheck coupon conventions.

## Goal

Three layers, each a public, documented library API usable from other
crates, deterministic, CPU-only and cross-platform (pure Rust plus rayon, no
GPU or platform-specific code; results identical across thread counts).

1. **Accessibility map** (`chipwise-contact`). For a batch of surface points
   (with normals and optional tip offsets), compute the set of accessible
   tool directions for a tool assembly against a `ClearanceScene`, on a
   hierarchical, deterministic sphere discretization (for example a
   subdivided icosahedron or HEALPix-like grid with stable cell ids) instead
   of the flat Fibonacci hemisphere. Certified like today's clearance: a
   direction cell is `Clear` only if the clearance lower bound holds for
   every direction in the cell (use a conservative cone/cap bound, e.g.
   test the cell's centre with the margin reduced by the swept bound of the
   tool over the cap angle), `Blocked` if a witness proves collision at a
   sample, `Unknown` otherwise; refine Unknown cells adaptively to a
   requested angular resolution. Prune by the normal cone (directions
   beyond the configurable max angle to the surface normal are skipped) and
   reuse coarse results between neighbouring points where certified.
   Batch-shaped API (`accessibility_map(scene, assembly, &[AccessPoint],
   &MapOptions) -> Vec<AccessMap>`); keep the existing `accessibility()` and
   `hemisphere()` working unchanged (they may be reimplemented on top if
   byte-identical). Report per-map counters (cells tested, refined,
   pruned) into the plan-time counters.
2. **Machine-aware accessible orientation** (`chipwise-camcore`). Intersect
   each map with the machine's admissible set (from the profile via
   `MachineAdmissible`/kinematics: rotary limits, tilt cone, continuous vs
   limited rotaries, setup mount), so suggestions are only directions the
   selected machine can reach. Then an axis policy wrapper
   (`Accessible { primary: &dyn AxisPolicy, .. }` or equivalent) that, for a
   pass, builds a layered graph over guide samples (nodes = accessible,
   admissible direction cells near the primary policy's request; edge cost
   = angular change and joint-space change, with a max angular rate
   constraint; node cost = deviation from the primary request) and solves
   it by dynamic programming (Plakhotnik and Lauwers). Output exact
   orientations that the existing pipeline then re-solves contact for,
   smooths and certifies. Where no accessible path exists, split the pass
   with a located, typed refusal (which samples, why: no access vs no
   admissible). With every point fully accessible and the primary policy
   admissible, output must be identical to the primary policy alone.
3. **Automatic 3+2 setup suggestions** (`chipwise-ops-rotary`, next to the
   indexed orchestration). Given a part, a face selection (camcore
   `Selection`, default all faces), a tool, a machine profile and setup
   mount, sample the selected surface (deterministic, area-weighted, with a
   stated density), build accessibility maps for a vertical-style fixed axis
   (3-axis cutting at a fixed orientation: a point counts as covered by
   direction d if d is in its map and the point's normal is within the
   strategy's allowed angle of d), and choose a small ranked set of fixed
   orientations by weighted greedy set cover (area-weighted, with a penalty
   per extra index and a preference for directions with larger certified
   margin and smaller rotary motion). Each suggestion is returned as an
   `Orientation::ToolAxis` plus the resolved `Index` from
   `indexed::resolve`, covered area/fraction, faces covered, and the
   uncovered remainder (faces and area, with reasons). Options: max number
   of indexes, minimum coverage gain per index, allowed normal angle, tool
   assembly. Expose it in the app (`chipwise-cam`/server) as a read-only
   suggestion endpoint or job helper next to the existing setup insight;
   do not change the planning of existing jobs.

## Generality

No Z-up, no named machine: machines come from profiles (test on the generic
`xyz`, `xyza-table`, `xyzac-table-table`, `xyzbc-head-table`,
`xyzbc-head-head`, plus a limited-tilt profile). Pluggable: the map works
from any `ClearanceScene` (part, fixtures, holder) and any `Assembly`; the
admissible intersection works from any `Admissible`. Forbid unsafe,
missing_docs, no panics on bad input, typed errors with locations.

## Tests and gates

- **Differential**: on the existing clearance fixtures and the mold, blade
  and pocket coupons, every `Clear` cell is clear at dense samples inside
  the cell (exact query), and every `Blocked` cell has a verified witness;
  compare against brute-force `accessibility()` on a dense direction set.
  Determinism across `RAYON_NUM_THREADS=1` and default.
- **Orientation**: a deep-cavity coupon (or the existing tilted-finishing
  one) where a vertical holder collides: the `Accessible` wrapper around
  `LeadLean` completes with zero collisions and zero gouge, the axis stays
  inside the machine cone and below the angular-rate limit, on two 5-axis
  profiles and both TCP dialects through the posted-replay oracles. Fully
  open surface: output identical to `LeadLean` alone.
- **Auto 3+2**: a block with features on five faces (pockets/holes on top
  and four sides, extend an existing camcheck coupon or add one): on a
  5-axis table-table profile the suggestions are the five face normals
  (within the grid resolution, snapped to the exact normal when the
  sampled faces are planar) covering ≥ the stated fraction; on a
  limited-tilt profile, unreachable sides are reported as uncovered, not
  suggested; on `xyz`, only the top. An undercut that no fixed direction
  reaches is reported uncovered with its faces.
- **Mutations** (must fail): holder omitted from the map (a suggested or
  chosen direction then collides in the simulator), machine limits ignored
  (a suggestion fails `indexed::resolve`), Unknown cells treated as Clear
  (differential test catches a collision).
- **Plan-time budget**: record map and suggestion time in the counters;
  asserts only under `CHIPWISE_ENFORCE_PLAN_BUDGET=1` (e.g. the five-face
  block suggestion < 2 s, a 1,000-point map at 2° < 1 s in release on the
  dev box), following the existing convention.
- Baselines under `cam/acceptance/metrics/` for new cases, fast tier;
  explain every moved number. Existing baselines must not move.

## Boundaries

`crates/chipwise-contact/src/clearance/**` (new `access_map` module),
`crates/chipwise-camcore` axis-policy additions, `crates/chipwise-ops-rotary`
(new auto-index module), app/server wiring for the suggestion endpoint, new
coupons/gate tests, metric baselines, READMEs. Do not change existing
strategy behaviour or existing contact query results.

## Deliver

READMEs for the three layers (semantics, certification argument and its
assumptions, options, limits). Commands with results via
`nix develop ~/src/github.com/gardnervickers/chipwise -c ...`:
`cargo build --workspace --locked`; tests for contact, camcore, ops-rotary,
camcheck, gate, cam, cam-server; clippy `--no-deps`; fmt on changed crates;
layers; then `scripts/check.sh --fast` (NOT the full check.sh). Two to four
commits with robo-git on the current branch (do not push). Final summary
with numbers: map cells tested/pruned and time, differential results,
orientation results per profile, auto 3+2 suggestions and coverage per
profile, mutation results.
