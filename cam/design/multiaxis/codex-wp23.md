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

## Status

The production registry exposes all six hole strategies. The app also
accepts its saved `spot`, `holes`, and `tap` kinds. The adapter preserves
recognized STEP hole axes and wall IDs. It resolves mouth containment,
physical avoid zones, and the operation's tool and depth settings, then
hands the operation to the shared chain with the incoming stock snapshot.
A wholly skipped operation emits no path or stock commit. Axis mismatch and
already-cleared notes carry part-frame coordinates.

The strategy keeps drill and tap intent in canonical Cycle spans and
bores larger diameters with compensated helices and a finishing circle.
Cycle approaches and between-hole transfers use checked R and initial
planes. Sample jobs use a long-reach spot tool and an authored Ø5 pilot
and M6 tap on selected Ø6 bores that model the major diameter.

### Coupon verification

The eight focused hole tests cover the compound 25° X then 40° Z mount,
the pocket-floor R plane after a committed cut, a repeated drill, an
obstructed R-plane transfer, and mixed same-diameter and interpolated
boring. The coupon plans with one and four Rayon threads produced identical
canonical and posted bytes. The fast timing gate measures the first hole
plan against the committed pocket-floor stock with a fresh query view and
scene. It includes cycle planning, linking, and validation. The preceding
pocket cut is committed before the timer starts. The measured cold plan
took 28.735 ms against a 50 ms limit.

At 0.08 mm replay spacing the plate removed 12.929785 mm³. It measured
zero gouge, collisions, and rapids through stock. The largest axis,
diameter, and depth errors were 0.043145, 0.044068, and 0.028571 mm against
limits of 0.180, 0.180, and 0.144 mm. Posted and canonical replay tip
positions agreed within 0.000022 mm against a 0.002 mm limit.

LinuxCNC replay saw four G81 blocks and one each of G82, G83, G73, G85, and
G33.1, with a G80 after each cycle. Focused post tests also cover G89
and a profile with canned cycles disabled. G86 intent lowers to explicit
spindle stop, withdrawal, and restart on LinuxCNC.

| Deliberate mutation | Gate that failed |
| --- | --- |
| Ignore the blind drill point length | Blind hole depth |
| Put the R plane below stock | Rapid through stock |
| Remove the full-retract peck | G83 cycle word |
| Omit the helix cutter-radius compensation | Large bore diameter |
| Reverse the hole axis | Gouge |

### Shared-crate changes

- `chipwise-camcore` adds cycle-aware linking, including swept checks
  for initial approaches, R-plane transfers, the cutting stroke, and
  physical avoid zones. The hole-mouth selection helper reuses the existing
  selection projection and footprint rules. The canonical cycle and normal
  feed-assignment path use the same rigid-tap pitch rule.
- `chipwise-gate` exposes the shared planning environment and linker for a
  strategy entry point that returns typed hole notes.
- `chipwise-kinematics` adds an opt-in XYZ rigid-tapping fixture for the
  coupon. Existing lowering retains stationary rotaries and the explicit
  physical legs of each cycle.
- `chipwise-post` emits LinuxCNC G33.1 and checks synchronized pitch and
  reversals on independent readback. It accepts native per-revolution tap
  feed for ISO G84 and honors a machine profile's `canned_cycles: false`.
- `chipwise-sim` maps the cylindrical boring-bar envelope and compresses
  unchanged coordinate runs when sparse cuts in box stock exceed the native
  boundary budget. The 401³ box regression meshes below 10,000 triangles.
  The compact boundary agrees with the dense contour at 324 signed-distance
  probes within 0.000001 mm. Successful dense contours retain their previous
  output. Existing G-code decoding and stock replay already handle the
  physical cycle legs, so this package required no decoder changes.

Pass 2 adds native stock enclosure and empty-volume queries in
`chipwise-stockview`. For a Cartesian cylinder, `chipwise-sim` checks the
full transverse width of the intersecting ray cells and their axial
intervals. Any occupied point needs an uncut vote, so ruling out an uncut
interval on all three axes certifies the requested volume. The checks read
one immutable incoming snapshot throughout a move.

`chipwise-camcore` uses these certificates for approaches, retracts, and
stock clearance of the non-cutting assembly. It can subdivide the drill
point into tighter bounding cylinders for an approach into an existing
spot. A short R-plane transfer without a local certificate uses the
checked initial plane. A required check without a local certificate
builds and shares the original distance source and stock scenes on demand.
Interpolated bores opt in to the same local stock checks through the
standard linker. Their final batch is checked by the linker and replayed
by the app when a subsequent operation or a final stock request needs it.
An orbit that keeps the cutter over the centre runs a continuous helix
with a single finishing circle at depth. Wider bores retain their
successive radial passes at each level. The linker still checks the
finished part, fixtures, and avoid geometry.
The sparse-box contour remains available for mandatory fallback checks
and general mesh consumers, including a following operation that requests
the boundary of a large blank with sparse cuts.

`chipwise-stockview` preserves the elapsed time of a straight cycle
withdrawal while reusing the stock sweep of the plunge and approach it
retraces. The manifold Ø5 pilot reproduced a tangent-ray collision of
6.98 × 10⁻⁸ mm³ on that exact withdrawal. The regression still detects
an actual rapid approach through stock. Independent posted replay
continues to check the expanded motion.

### Cold bracket profile

Wall time in milliseconds for the two Ø9 G83 holes at 0.10 mm tolerance,
after three spotting operations and the Ø4.2 drill. Both runs used the
`ci` profile, four Rayon threads, a fresh operation cache, and stage timing
spans. The incoming stock settle is timed separately from operation
planning. The job-level STEP import and recognition ran once before
planning. In the baseline run, STEP analysis took 614 ms and setup
geometry took about 55 ms.

| Stage | Before | After |
| --- | ---: | ---: |
| Settle prior cut into incoming stock | 22.859 | 22.510 |
| Acquire stock snapshot | <0.001 | <0.001 |
| Map recognized hole targets and apply selection | 0.034 | 0.034 |
| Build scene and chain | 2.147 | 2.046 |
| Build cycles and query mouth heights | 0.106 | 0.112 |
| Resolve initial plane, including stock boundary and BVH before the change | 2,017.381 | 0.002 |
| Stock boundary meshing within initial-plane time | 771.498 | 0 |
| Link and check sweeps | 2,392.810 | 264.292 |
| Validate canonical path | 0.007 | 0.001 |
| Prepare successor sweep | 0.039 | 0.022 |
| **Cold operation planning** | **4,429.544** | **266.624** |

After the change, the two part gouge sweeps account for 264 ms of the
link stage. At this tolerance Pass 1 exceeded the stock boundary triangle
budget on the subsequent bracket hole groups.

### App verification

The bracket and manifold jobs passed canonical validation, LinuxCNC post
and decode, independent stock replay, and setup-sheet generation. The
mold plans zero holes. The sample gate requires every operation to report
fresh planning against the incoming stock and finish in under 1,000 ms.
It logs a warning above 250 ms. The timer excludes settling the previous
operation into stock. The cold job wall time includes that work and setup
resolution. Both measurements exclude STEP import, posting, and independent
posted replay. The repeat preview checks cache reuse and canonical byte
equality. The metrics record cold times in
`cam/acceptance/metrics/holes/workbench-samples.json`.

| Sample | Measured holes | Cold job (ms) | Cold operation range (ms) | Max diameter error (mm) | Max depth error (mm) | Max gouge (mm) | Collisions / rapid through stock |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | 10 | 2,367.7 | 3.6–352.6 | 0.200 | 0.000 | 0.01483 | 0 / 0 |
| Manifold | 5 | 1,300.7 | 16.1–436.2 | 0.200 | 0.248 | 0.000 | 0 / 0 |
| Mold | 0 | — | — | — | — | — | — |

All 13 fresh operations passed the 1,000 ms gate and seven met the
100 ms target. The run warned on the bracket's three-hole spot (275.5 ms),
Ø9 drill (321.1 ms), Ø20 bore (352.6 ms), Ø15 counterbore (262.0 ms), and the
manifold's Ø6.8 bore (436.2 ms). The sample timing run was separate from
the instrumented bracket profile.

The sample jobs use the default 0.10 mm planning tolerance, 0.5 mm replay
spacing, and unfixtured setups. The coupon covers fixture-aware R-plane
fallback. The manifold's blind tap allowance clears the Ø5 drill point
above the flat CAD floor. Its replay probes the tap's annular floor at
the programmed depth. The diameter and depth error limits are 2.20 mm
and 1.10 mm. The bracket's gouge reading is below both the 0.10 mm job
tolerance and the 0.04 mm upper bound on input STEP tessellation
deflection. The plate coupon uses 0.02 mm tolerance and verifies the
individual feature dimensions.

The bracket recorded 15 G80 cancellations and the manifold recorded six.
Rotaries were stationary during all cycles. Posted file sizes dropped
from 5,196 to 3,538 bytes for the bracket and from 19,689 to 6,585 bytes
for the manifold with the continuous bore paths. Replay removed
9,605.541 mm³ from the bracket and 3,527.482 mm³ from the manifold.
The manifold's changed bore path and longer blind tap allowance changed
its removed volume from the previous 3,536.977 mm³.

Set `CHIPWISE_HOLES_SAMPLE_OUT` to save the job and Workbench drafts and
regenerate the metrics.

```sh
CHIPWISE_HOLES_SAMPLE_OUT=/tmp/chipwise-wp23-samples RAYON_NUM_THREADS=4 \
  CARGO_BUILD_JOBS=8 CARGO_TARGET_DIR="$PWD/target" \
  nix develop /home/gvickers/src/github.com/gardnervickers/chipwise -c \
  cargo test --locked --profile ci -p chipwise-cam --lib production_hole_samples \
  -- --ignored --nocapture
```

### Project checks

All eight focused hole tests and five stock clearance tests passed.
Facing-only canonical plan SHA-256 digests matched before and after
for the bracket, manifold, and mold. The server cache regression now
expects six toolpaths from the default manifold job and still verifies
reuse after restart and regeneration of one corrupted entry.
All six fast CAM acceptance cases passed with zero failing baseline
changes. All 2,072 Python tests and the frozen feeds fixture check passed.
The Nix `scripts/check.sh --fast` rerun passed changed-file formatting,
crate layers, and the server unit suite. Four of 16 Workbench API tests
hit the 300 s wait for a job plan to publish. They cover bulk edits,
overlapping imports, readiness, and setup sheets for the default bracket.
The isolated overlapping-import test passed with the harness's wait
set to 900 s. The optional isolated bulk-edit retry was stopped after
19 minutes. The remaining Rust checks, including the app doctests and
workspace import, passed in separate Nix runs. The fast command and
these continuations recorded 1,072 passing Rust tests.

### Pass 3 Workbench API

Ran `readiness_names_operations_without_a_strategy_until_disabled` alone
in an `eeae19c` scratch worktree, on `6916bf4`, and with the fix. Each run
used the Nix `ci` profile and the default 300 s test wait. Times exclude
compilation. The shared host was under load throughout the comparison.

| Wall time | Pre-WP-23 (`eeae19c`) | Pass 2 (`6916bf4`) | Pass 3 |
| --- | ---: | ---: | ---: |
| First revision native planning | 1.692 s | 5.583 s | 4.660 s |
| First revision motion summary | 0.027 s | 324.846 s | 0.568 s |
| First revision background verification | 0.719 s | — | 0.634 s |
| **Isolated test** | **17.92 s, passed** | **331.59 s, timed out** | **36.53 s, passed** |

The Pass 2 run hit the plan-publish wait at 300 s. Its runtime waited for
the blocking worker to return before reporting the failure. The baseline
checked 20 revisions and Pass 3 checked 10 because more operations have
planners. In the Pass 3 first-revision verification, lowering took 167 ms
and stock replay took 465 ms.

The motion summary and verifier both lower inter-operation repositions.
Adding hole paths exposed repeated narrow-phase distance queries over all
assemblies in the setup. `chipwise-kinematics` now allows a clearance
provider to certify a stationary pose or a straight, fixed-axis segment
before the adaptive sweep. `chipwise-contact` uses the union of the end
boxes to check the full swept solid against each obstacle and its required
margin. It covers open-mesh probe travel with certified exterior radii.
`chipwise-camcore` checks both the fixed scene and the stock, and the app
and gate apply that check to every assembly. Inconclusive checks and rotary
travel still use the adaptive sweep. The server timing spans now report
verification lowering and stock replay separately.

For a bracket job with facing and a spot cycle, the complete plan JSON and
LinuxCNC program were byte-identical before and after the change. The
focused clearance tests also cover open-mesh winding outside the boundary
box and a translation with an enclosure too close to certify.

The standalone `chipwise-cam-server` package run passed all 46 tests. The
final fast run also passed all 16 API tests in 85.64 s with the existing
waits. This includes plan publication and revision-specific verification.
`scripts/check.sh --fast` passed 1,078 Rust tests and 2,072 Python tests.
The six CAM acceptance cases passed with zero failing baseline changes.
All eight hole tests passed, including the 50 ms cold pocket-floor
planning gate and the five mutations above.

The isolated cold sample rerun passed all 13 operation gates at 0.10 mm
tolerance. The slowest bracket and manifold operations took 764.2 ms and
616.2 ms against the 1,000 ms limit. The mold planned zero holes. All
posted replay metrics matched the Pass 2 baseline. In the earlier run
alongside the fast suite, the manifold bore took 1,323.1 ms and failed its
timing gate. Both runs used the existing gate and four Rayon threads.

## Upstream gaps

- **Cosmetic threads.** The sample STEP files model the M5 and M8 threads
  at the pilot diameters. Planning refuses a tap whose major envelope would
  cut into those retained walls beyond tolerance. A finite thread envelope
  shared by contact, stock commit, and posted deviation measurement would
  let the app qualify these cosmetic threads against their authored intent.
  The end-to-end jobs exercise tapping on the samples' separately modeled
  Ø6 bores. Simulation checks the cylindrical tap envelope and the
  synchronized stroke. It cannot measure thread form.
- **Local clearance coverage.** The box proof works at arbitrary fixed
  axes. The tighter cylindrical proof applies to Cartesian axial moves.
  A narrow inclined approach whose bounding box cannot certify clearance
  can still require the contour and its existing mesh budget.
- **Remaining cold costs.** Part gouge sweeps dominate the Ø9 cycle.
  Interpolated bores spend their planning time resolving and checking
  the curved cuts. Sweeping those paths into the next operation's stock
  can also dominate the cold job wall time.
- **Close-clearance repositioning.** The Workbench uses adaptive clearance
  for rotary moves and straight segments whose enclosure cannot certify
  the margin. Close moves can still require detailed geometry queries.
- **Tap controller support.** LinuxCNC G33.1 uses the mounted positive Z
  axis with TCP disengaged. Posted replay measures nominal synchronized
  motion and reports the controller-dependent spindle reversal overtravel.
- **Lab listing.** The strategy-local coupons produce tracked camcheck
  evidence. The Lab's built-in case registry still needs an extension point
  to discover a strategy without adding a harness dependency on it.

## Pass 2: real plan time (review findings)

Reviewer findings on pass 1:

1. **The timing gate measures cache hits.** Warm per-operation times are
   0.0 ms because the operation cache returns the stored result. The gate
   must measure planning work. Cold per-operation times are 0.3 to 4.9 s on
   the bracket and 1.5 to 1.9 s on the manifold, and the bracket cold job is
   27.7 s. The requirement is well under 1 s per sample hole operation with
   no cache, against the incoming stock; target under 100 ms.
2. **Sample tolerance was loosened to 0.35 mm** to avoid the stock boundary
   triangle budget. Samples must plan at the job default (0.10 mm).

Do:

1. Profile one cold bracket hole operation (`--profile ci`, timing spans or
   `nix shell nixpkgs#perf`). Break time down by stage: hole recognition and
   selection, stock snapshot/boundary rebuild, scene build, cycle planning,
   link checks, validation. Report the table before and after.
2. Fix it. A hole strategy needs stock only at the hole mouths and along
   short R-plane transfers: query the stock view locally (column heights /
   dexel or ray queries at the hole positions, swept checks against the
   existing stock representation) instead of meshing a full committed stock
   boundary per operation. If the chain forces a full boundary rebuild for
   every operation, make that lazy or incremental in the owning crate with
   behaviour preserved (other operations' canonical and posted bytes
   unchanged), and list the change. Revert the sparse-box boundary
   compression in `chipwise-sim` if it is no longer needed; if it stays,
   justify it in Status.
3. Gate: a fast (not ignored) test that plans a hole operation cold (cache
   bypassed or cleared) on a coupon with committed prior stock and asserts
   under 50 ms; the sample test asserts each cold hole operation under 1 s
   (warn above 250 ms) at 0.10 mm tolerance. Record cold times per
   operation in `workbench-samples.json`; drop or relabel the warm-job
   number so it is not mistaken for plan time.
4. Rerun focused tests and `scripts/check.sh --fast`. Update Status (replace
   the timing tables) and Upstream gaps. Commit; do not push.

## Pass 3: Workbench API regression (review finding)

The reviewer's own `scripts/check.sh --fast` run (load average 12 to 30 on
the box) failed 5 of 16 tests in `chipwise-cam-server --test api` after
1,238 s: four hit the 300 s "job plan completed" wait (api.rs:215) and
`edit_response_publishes_plan_and_verification_tracks_each_revision`
timed out waiting for verification. Pass 2 saw the same timeouts. Treat
this as a regression from this branch until shown otherwise.

1. Run one failing test alone (for example
   `readiness_names_operations_without_a_strategy_until_disabled`) at
   `eeae19c` (the pre-WP-23 base, in a scratch worktree under
   `~/src/github.com/gardnervickers/chipwise-wt/`) and at HEAD. Report both
   wall times.
2. If HEAD is slower, find where the server-side default job plan and
   verification spend their time now that hole operations are registered
   (likely: stock commit/boundary after each hole op, posted replay or
   verification of cycles, or later operations' stock against hole-cut
   stock). Fix it so the server tests finish within their existing waits
   with margin, without raising the waits. Keep the Pass 2 gates.
3. Rerun the whole `chipwise-cam-server` test target and
   `scripts/check.sh --fast`. Add the before/after times to Status. Commit;
   do not push. Remove the scratch worktree when done.
