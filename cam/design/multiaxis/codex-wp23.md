# WP-23 brief: hole cycles

Read `cam/design/multiaxis/cam-library-plan.md` sections 4.5, 5.3, 5.4, 5.9,
5.11, 6.1 (the "Hole cycles" row and "standard gates"), 7, 8 (rules and the
WP-23 row) and 8A.6, and `cam/design/multiaxis/conventions.md`. Read
`codex-wp20.md` and `codex-wp21.md` (their Status and Upstream gaps sections
especially) and `codex-in-process-stock.md`: this package follows the same
shape. This brief narrows them.

## Goal

Hole making as a real strategy on the new engine, registered in the app's
`NextRegistry` beside facing, profile and finishing, so the bracket and
manifold samples drill, tap and bore end to end in the app: plan, link, post,
simulate, setup sheet. Holes come from the part's detected hole features,
filtered by the operation's geometry selection (WP-14d `Selection`, in
`crates/chipwise-camcore/src/select.rs`, present on this branch), and respect
the in-process stock. Planning must be fast: a test gate asserts well under
1 s per sample hole operation warm (target under 100 ms).

## Scope

App operation kinds already in `operation_catalog()` and `cutting.rs`:
`spot_drill`, `drilling`, `reaming`, `tapping`, `counterbore`, `bore`. For
each, register a `NextPlanner` (one strategy module, one adapter; several
registration lines). `thread_mill` and `chamfer` are out of scope.

- **Canned cycles** (`Span::Cycle` with `HoleCycle`): spot and drill (G81),
  dwell/counterbore-with-dwell (G82), full-retract peck (G83), chip-break
  (G73), ream and bore feed-out (G85/G86/G89 as `CycleKind` provides), rigid
  tap (G33.1 / G84 per the existing post and machine profile). Choose the
  cycle from the operation fields (`peck_mm`, dwell, chip break, tap pitch
  from the tool or feature thread). Use the existing `CycleKind`,
  `HoleCycle`, validation, feeds assignment (`camcore/src/feeds`) and TCP
  post emitter (`chipwise-post/src/tcp/emit/cycle.rs`). Check what the app's
  chain (`crates/chipwise-cam/src/chain.rs`, `chipwise_gate::chain`) does
  with `Cycle` spans today in linking, lowering, posting, simulation and
  posted replay. Where any stage drops, rejects or mis-simulates cycles, that
  is the main gap to close; see "Shared-crate changes" below.
- **Expanded moves**: the simulator and replay must see the real motion. If
  the post emits a canned cycle, the readback/decoder must expand it (G81 to
  G89, G73, G83, G33.1) for simulation; if a machine profile lacks canned
  cycles, the post emits expanded moves instead. Pick whichever the existing
  post and decoder already support for LinuxCNC; do not build both if one
  exists.
- **Bore and counterbore larger than the tool**: helical interpolation
  (helix down at the stated pitch, finishing circle at depth, arc or line
  retract to centre) as camcore helix passes, not a cycle. Hole diameter
  equal to the tool diameter (within tolerance) uses a drill or ream cycle.
- **Axis**: each hole's axis comes from the feature. Holes whose axis matches
  the setup tool axis are planned; others are skipped with a typed note
  (cross-holes belong to WP-30 indexed work). The strategy itself takes the
  axis as a vector, never assumes +Z, and is tested at a tilted fixed axis.

## Strategy requirements

1. **Inputs.** A list of holes (position, axis, top, depth, diameter,
   through or blind, thread pitch if tapped), cycle parameters, clearance and
   retract planes. Validate; typed `PlanError`s with location, never panic.
2. **Hole source.** The adapter reads hole features from the analysed part
   (`chipwise-part-insight` `HoleGroup`/`HolePosition`, or the app's resolved
   hole targets the old engine used), maps them to the setup frame, and
   filters them through the operation's `Selection`: target faces and
   containment (a hole is selected when its mouth is inside a selected
   boundary or its wall faces are targets), and avoid zones. Default
   selection with no user geometry: every hole the operation kind applies to
   (by diameter and tool, as the old feature mapping did).
3. **Depth.** Drill tip depth accounts for the tool point angle for blind
   holes and adds breakthrough for through holes; spot depth from the spot
   diameter and point angle; tap depth from thread length minus a lead
   allowance. Document each rule in module docs.
4. **In-process stock.** Use the stock view the chain supplies. The R
   (retract) plane is just above the stock surface at each hole, not the part
   top, so a hole in a pocket floor does not air-drill from the top; the
   clearance between holes respects the stock. A hole whose material is
   already removed to depth by an earlier op is skipped with a note.
5. **Ordering and links.** Order holes to shorten travel (nearest-neighbour
   plus 2-opt is fine; deterministic). Links between holes in a cycle use the
   cycle's retract mode (R plane when the straight path at R clears stock and
   part, else initial plane). Helical bores link through `StandardLinker`.
6. **Speed.** No per-hole scene builds. Reuse the chain's contact and
   clearance scene. Planning a sample hole operation must stay under the
   gate below.

## Shared-crate changes

Plan rule: strategies do not add stock, contact, linking or post code. This
package is the exception the plan names ("WP-14 to WP-16" dependencies) for
the cycle path only: if `Cycle` spans are not carried by the linker,
lowering, post, simulation or replay in the app chain, make the smallest
behaviour-preserving change in the owning crate (`chipwise-camcore/src/link`,
`chipwise-kinematics`, `chipwise-post`, `chipwise-gcode`, `chipwise-sim`,
`chipwise-gate`) so they are. Existing canonical and posted bytes for other
operations must not change. List every shared-crate change in Status. Keep
G1 gate-extension edits in their own commit (`scripts/check_gate_extension.py`).

## Oracle tests (D9)

`chipwise-camcheck` coupons and the standard gates (valid path, lowering,
zero gouge, zero collisions, zero rapids through stock, deterministic bytes
across thread counts). Fast tier within the conventions budget.

- Hole coupon: blind and through holes of several diameters, one tapped, one
  counterbored, one larger bore, one in a pocket floor. In the simulated
  stock, each hole's axis position, depth and diameter match the feature
  within tolerance.
- Posted program for LinuxCNC contains the expected cycle words (G81, G83,
  G73, G84 or G33.1, G82, G85-G89 as chosen), G80 after each cycle block, and
  no cycle with a rotary in motion. Count them.
- Retract heights: R plane above stock at each hole; no rapid at or below
  the stock surface.
- Tilted fixed axis (25 degrees about X then 40 about Z): part-frame
  results agree with Z-up within tolerance.
- Mutations that must fail at the expected gate: depth ignores point angle
  (blind depth), R plane below stock (rapid through stock), peck missing
  (cycle word check), helix radius not compensated for the tool (bore
  diameter / gouge), wrong axis sign (gouge or collision).
- Metrics baseline under `cam/acceptance/metrics/holes/`.

## App adapter and end to end

Implement the planners in `crates/chipwise-cam/src/engine/holes.rs` (plus
`holes/tests.rs`) and register them in `NextRegistry::production()`. Map the
operation fields (tool, cycle choice, peck, dwell, stock to leave, depth
overrides, clearance) to strategy inputs; list unmapped fields in module
docs. Use the setup's tool axis.

End to end: for the bracket and manifold samples, plan a job with its hole
operations through the app as the facing and contour sample tests do
(toolpath, simulation, posted program decode, setup sheet). Assert valid
toolpath, every selected hole present in the simulated stock at depth and
diameter, cycle words posted, no gouge, no collision, no rapid through
stock. Add an env var (`CHIPWISE_HOLES_SAMPLE_OUT`) to save the jobs for the
workbench. Mold has no holes; assert it plans zero holes without error.

**Plan-time gate**: record warm and cold plan time per sample hole
operation in `cam/acceptance/metrics/holes/workbench-samples.json` and
assert under 250 ms warm in a fast (not ignored) test if the samples load
fast enough, else in the sample test plus a coupon-level fast test asserting
under 50 ms.

## Owned paths

- `crates/chipwise-ops-prismatic/src/holes.rs` and `src/holes/`, the crate's
  `lib.rs` and `Cargo.toml` lines, `tests/holes*`.
- `crates/chipwise-cam/src/engine/holes.rs`, `holes/tests.rs`, the
  registration lines, `Cargo.toml` lines, minimal hooks.
- `cam/acceptance/metrics/holes/`.
- Server tests that enumerate registered kinds: update expectations only.
- The shared-crate cycle-path changes above.
- This brief.

## Port source

Upstream camlib (MIT) at the pinned revision: `nix develop -c python
cam/scripts/fetch_camlib.py --port-source`; `src/holes.rs` and its cycle
helpers. Port behaviour, not structure; MIT attribution header per
conventions.

## Process

Work in this worktree on branch `wp23-holes`. Commit with `robo-git commit`
in reviewable steps (cycle path fixes, strategy and coupons, app adapter).
Use `CARGO_BUILD_JOBS=8` and `CARGO_TARGET_DIR=$PWD/target`. Run focused
tests and `nix develop /home/gvickers/src/github.com/gardnervickers/chipwise
-c scripts/check.sh --fast`. Do not run the full suite. Do not push. Finish
by appending `## Status` (what passes, plan times, measured numbers against
thresholds, mutations and where they failed, shared-crate changes) and
`## Upstream gaps` to this brief.
