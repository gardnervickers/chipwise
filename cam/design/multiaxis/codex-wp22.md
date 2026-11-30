# WP-22 brief: pocket and adaptive clearing

Read, in this order: `cam/design/multiaxis/cam-library-plan.md` sections 6.1
(Pocket and Adaptive 2D rows, standard gates), 7, 8 ("First strategies",
WP-22 and WP-25 rows) and 8A; `cam/design/multiaxis/conventions.md`;
`cam/design/multiaxis/spike-s2.md` in full (the decision, the six defects,
"WP-22 contract" and "Acceptance and performance"), with
`cam/spikes/s2-adaptive/` as the prototype; and
`cam/design/multiaxis/adaptive-acceptance-open-edges.md` (the mold
acceptance case). Then look at how facing is built and registered
(`crates/chipwise-ops-prismatic/src/facing.rs`,
`crates/chipwise-cam/src/engine/facing.rs`) and how the app supplies
committed in-process stock and caches operation results
(`crates/chipwise-cam/src/engine/{stock,operation_cache}.rs`,
`cam/design/multiaxis/codex-in-process-stock.md`). This brief narrows them.

## Goal

Constant-engagement adaptive clearing and pocketing on the new engine,
written once in general form, registered in the app so the samples' roughing
operations plan with it. The kernel is S2's kernel B (incremental stepping on
a cleared-material raster in chart coordinates). camlib's DiskFront is not
ported; it stays a reference only.

## Owned paths

- `crates/chipwise-ops-prismatic/src/{pocket,adaptive}*`, the crate's
  `lib.rs`, `Cargo.toml`, `tests/` and `tests/fixtures/`.
- In `crates/chipwise-cam`: a new `src/engine/roughing.rs` (or similar)
  adapter, its registration line, and the smallest hooks needed.
- `cam/acceptance/metrics/{pocket,adaptive}/` baselines.
- This brief.

Do not edit `crates/chipwise-ops-prismatic/src/contour*` (WP-21 is in flight
on other branches), `crates/chipwise-gate*`, or `scripts/`. Changes to
`chipwise-camcore`, `chipwise-geom`, `chipwise-stockview`, `chipwise-contact`
or `chipwise-sim` are allowed only where the kernel genuinely needs shared
support (for example a chart stock section query or a linker hook for
stay-down routes); keep each such change small, in its own commit with tests,
and explain it. If a needed change is large, record it under "Upstream gaps"
and work around it.

## Requirements

### Correctness (each is a test)

1. **Levels.** A level family (trait, per the S2 contract) produces planar
   levels along the setup's tool axis at any fixed orientation. Levels are
   spaced at no more than the operation's stepdown from the first material
   depth to the floor. Every level that contains removable material emits
   cutting moves. No level is skipped or cut deeper than one stepdown below
   the previous one. Read the stepdown from the operation; never hard-code it.
2. **Stock-aware.** Each level's removable region is the committed incoming
   stock section (from the app's in-process stock, so a roughing after facing
   does not recut faced material) minus the part shadow grown by the radial
   allowance, with the floor allowance on the last level. Engagement is
   computed against in-process stock, not the region boundary.
3. **Open edges and entry.** Classify each level's region boundary into open
   (on or outside the stock boundary, approachable from air) and closed
   (geom2d `classify_open_edges`). A region with an open edge is entered from
   air; no helix or plunge into material there. Enclosed regions (for
   example the mold's drafted pocket) use helical entry (port camlib's helix
   pitch/fit) or ramp, with the documented entry exception to engagement.
4. **No orbits in thin open bands.** Where the stock between an open edge and
   the part plus allowance is no wider than the engagement cap, clear it with
   straight or contour passes entered from air. Zero orbits (swept angle at
   least 300 degrees with radius below the tool radius) within 8 mm of the
   stock boundary on the mold.
5. **Engagement bound.** Stock-aware radial engagement never exceeds target
   plus 10 percent after entry, measured by an independent replay (camcheck /
   simulator), including recovery passes (S2 defect 1: recovery must steer at
   reduced target or trochoid, never full-slot). No full-width slotting
   followed by stepover anywhere: that is the slot-and-nub square wave.
6. **Walls followed.** The final pass at each level follows the part wall
   offset continuously. Material left at walls is at most the allowance plus
   the scallop/tolerance budget; the simulator reports no material-left
   regions outside the finishing allowance.
7. **Minimum radius and excursions.** Cutting path radius never below R/2
   (S2 defect 3; joins blended or linked). Zero tool-centre excursions outside
   the exact centre domain (S2 defect 6: test against the exact domain, not
   the raster).
8. **Phase independence.** Shifting the coupon by a fraction of a raster cell
   changes p95 engagement by at most 5 degrees (S2 defect 5).
9. **Standard gates** on posted replay: valid path, lowering, zero gouge
   beyond tolerance, zero collisions, zero rapids through stock, deterministic
   bytes at any thread count.
10. **Pocket.** A pocket strategy (offset or adaptive, choose and justify)
    for enclosed pockets with islands and open pockets, with finishing
    offset, using the same levels, entries and gates.

11. **Mutations that must fail at the expected gate:** skip one level
    (level schedule), treat every edge as closed (orbit and air-entry
    checks), drop recovery steering so residue is slotted (engagement),
    remove the radial allowance (gouge/allowance), disable the R/2 join
    blend (radius).

### Quality, with thresholds as metrics

- Lift count and lift time per case, with thresholds (S2 defect 4); stay-down
  links through cleared stock via the shared linker where a lift is slower.
- Steering peak (S2 defect 2) and p95/MAE engagement against the aim.
- Outside-band passes as one continuous loop per level where possible.

### Performance (landing gate)

Gardner's standing goal is extremely fast toolpath generation. Gate: on this
box in the `ci` profile, complete planning (sections, kernel, entry,
linking, clearance) of the mold's default roughing operation in at most 5 s
cold, the pocket coupon in at most 1 s, bracket and manifold roughing each
in at most 3 s. Record plan time per sample in the metrics baseline; a test
in the timing tier fails above the gate. Profile and report where time goes.
Parallelise candidate evaluation where useful but reduce in a fixed order
(deterministic bytes). If a gate cannot be met with a correct path, say so
with the profile rather than relaxing correctness.

## App

Register the planner for the app's `roughing` kind (pocket and adaptive
targets canonicalize to it; see `operation_targets::canonical_kind`), map its
catalog fields (stepdown, stepover, floor, radial and bottom allowance,
max engagement, cut direction, tool) and the setup mount, and plan against
the committed incoming stock from the app chain. Add an ignored end-to-end
test on all three samples like the facing one (toolpath, posted decode,
simulation, setup sheet) that asserts the acceptance items above on the
mold, and prints plan times. Save the planned sample jobs for the reviewer.
Produce per-level top-view plots (cut, link, rapid) as test artifacts under
the target dir for the mold.

## Process

Branch from `origin/main`. Commit in reviewable steps (level family and
sections; kernel; entry and links; pocket; app adapter; metrics). Run all
cargo commands inside `nix develop <repo> -c`, with `CARGO_BUILD_JOBS=8` and
your own `CARGO_TARGET_DIR`. Focused tests and `scripts/check.sh --fast`;
not the full suite. Commit with `robo-git commit`. Do not push. Finish by
appending a Status section (each requirement pass/fail with numbers, timings
and profile, metrics against thresholds, mutations and where they failed,
upstream gaps) to this brief and committing it. This is a large package: if
you run short, land the earlier steps green and list what remains.
