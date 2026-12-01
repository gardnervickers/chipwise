# WP-24 brief: chamfer and 2D deburr

Read `cam/design/multiaxis/cam-library-plan.md` sections 4.5, 5.3, 5.4, 5.9,
5.11, 6.1 (the "Chamfer and 2D deburr" row and "standard gates"), 7, 8 (rules
and the WP-24 row) and 8A.6, and `cam/design/multiaxis/conventions.md`. Read
`codex-wp20.md`, `codex-wp21.md` (Status, Upstream gaps and Pass 2 plan speed
especially) and `codex-in-process-stock.md`: this package follows the same
shape. This brief narrows them.

## Goal

Edge chamfering and 2D deburring as a real strategy on the new engine,
registered in the app's `NextRegistry::production()` beside facing, profile
and finishing, so the bracket and manifold samples chamfer their top edges
end to end in the app: plan, link, post, simulate, setup sheet. Edges come
from the part's B-rep, filtered by the operation's geometry selection (WP-14d
`Selection`, `crates/chipwise-camcore/src/select.rs`, read through
`job.selection()` and `PatternCtx::region`), and planning respects the
in-process stock. Arcs stay true arcs through to G2/G3.

## Scope

App operation kind `edge_chamfer` (and whatever aliases the app already maps
to it, see `operation_targets.rs`: `chamfer`, `deburr`). Tools: chamfer mill
and spot drill (any cutter whose `chipwise-cutter` profile has a conical
cutting segment; a tip diameter/flat is allowed). Multi-axis deburr along 3D
edges is WP-43 and out of scope.

## Strategy requirements

1. **Edges.** Sharp convex edges that are planar loops or chains normal to
   the tool axis (top edges of walls, pocket rims, hole mouths, boss tops).
   Detect from the B-rep with a dihedral threshold, chain them, orient with
   the retained material on one consistent side. Line and circular-arc
   segments stay analytic; the existing recognised-edge code in
   `crates/chipwise-cam/src/plan/operation_geometry/chamfer.rs` and
   `chipwise-part-insight` chamfer/edge data are a starting point, reuse
   rather than duplicate. Modelled chamfers (already-chamfered edges) are
   finished at their modelled size; sharp edges get the operation's chamfer
   width (deburr = small default width).
2. **Selection.** Default with no user geometry: every eligible edge
   reachable from the setup axis. With selection: edges on target faces or
   inside selected boundaries are kept, avoid zones remove edges (and the
   path must not enter them). Use `PatternCtx::region` / `Selection` as
   contour does; do not invent a second selection model.
3. **Geometry.** For chamfer width `w` at angle `a` (from the tool's cone
   half-angle), choose the tool contact diameter at the chamfer mid-depth
   plus a tip-offset (operation field, default so the tip clears the bottom
   of the chamfer by a small margin), and offset the edge chain by the
   effective radius at that depth into the material side. Use the
   arc-preserving geom2d offsets. Inside corners: the offset path is
   trimmed or rolled per geom2d; sharp outside corners roll around with arcs.
   Optional multiple passes (depth steps) when width exceeds a per-pass max.
4. **Collision.** The tool's full profile (cone above contact, shank,
   holder) must not hit adjacent walls or bosses. Check with the existing
   clearance scene / contact queries; where it would gouge, shrink the tip
   offset if that keeps the chamfer within tolerance, otherwise skip that
   edge portion with a typed note carrying part-frame coordinates.
5. **In-process stock.** Use the stock view the chain supplies. Edges whose
   material does not yet exist at the final edge (e.g. a wall not yet cut to
   size) are skipped with a note, not air-cut or overcut. Do not mesh a full
   stock boundary per operation; query locally (as WP-23 pass 2 and WP-21
   pass 2 learned).
6. **Links.** Ordering deterministic (nearest-neighbour fine); lead-in and
   lead-out arcs tangent on the free side, entry in air; links via
   `StandardLinker`.
7. **Axis.** Take the tool axis as a vector; test at a tilted fixed axis.
8. **Errors.** Typed `PlanError`s with location, never panic.

## Oracle tests (D9)

`chipwise-camcheck` coupons and the standard gates (valid path, lowering,
zero gouge, zero collisions, zero rapids through stock, deterministic bytes
across thread counts). Fast tier within the conventions budget.

- Coupon: block with a rectangular boss (sharp outer corners), a round boss,
  a rectangular pocket with corner radii, a through hole, and a boss close
  to a wall so the cone or shank would hit it. In the simulated stock, the
  chamfer width on each edge matches the request within tolerance, sampled
  along the chain.
- The close boss: zero gouge on the adjacent wall; either reduced tip
  offset within tolerance or a skip note.
- Arcs posted as G2/G3 for round edges (count them).
- Selection: one target face selects only its edges; an avoid zone removes
  an edge and the path stays out of it.
- Tilted fixed axis (25 degrees about X then 40 about Z) agrees with Z-up.
- Mutations that must fail at the expected gate: offset by tool radius at
  the tip not at depth (chamfer width), wrong side (gouge), no collision
  check (wall gouge/collision), arcs flattened (G2/G3 count).
- Metrics baseline under `cam/acceptance/metrics/chamfer/`.

## App adapter and end to end

Adapter in `crates/chipwise-cam/src/engine/chamfer.rs` (plus
`chamfer/tests.rs`), registered in `NextRegistry::production()`. Map the
operation fields (tool, width, tip offset, passes, stock to leave,
clearance, regions/target_key from the auto-deburr template in `lib.rs`) to
strategy inputs; list unmapped fields in module docs. Use the setup's tool
axis.

End to end: for the bracket and manifold samples, plan a job including its
chamfer/deburr operation through the app as the facing and contour sample
tests do (toolpath, simulation, posted program decode, setup sheet). Assert
valid toolpath, chamfer width on sampled edges in the simulated stock, arcs
posted, no gouge, no collision, no rapid through stock. Env var
`CHIPWISE_CHAMFER_SAMPLE_OUT` saves the jobs for the workbench. Mold: plans
whatever eligible edges it has, or zero without error.

**Plan-time gate.** Plan time is measured cold: cache bypassed or cleared,
against the committed prior stock, at the job's default tolerance
(0.10 mm; do not loosen sample tolerance). A fast (not ignored) test on the
coupon asserts under 100 ms cold; the sample test asserts each chamfer
operation under 1 s cold (warn above 250 ms). Record cold times per
operation in `cam/acceptance/metrics/chamfer/workbench-samples.json`. Do
not report cache-hit times as plan time.

## Owned paths

- `crates/chipwise-ops-prismatic/src/chamfer.rs` and `src/chamfer/`, the
  crate's `lib.rs` and `Cargo.toml` lines, `tests/chamfer*`.
- `crates/chipwise-cam/src/engine/chamfer.rs`, `chamfer/tests.rs`, the
  registration line, `Cargo.toml` lines, minimal hooks.
- `cam/acceptance/metrics/chamfer/`.
- Server tests that enumerate registered kinds: update expectations only.
- This brief.

Plan rule: strategies do not add stock, contact, linking or post code. If a
shared crate blocks you, make the smallest behaviour-preserving change in the
owning crate (other operations' canonical and posted bytes unchanged) and
list it in Status. Keep G1 gate-extension edits in their own commit
(`scripts/check_gate_extension.py`).

## Port source

Upstream camlib (MIT) at the pinned revision: `nix develop -c python
cam/scripts/fetch_camlib.py --port-source`; `src/chamfer.rs`. Port
behaviour, not structure; MIT attribution header per conventions.

## Process

Work in this worktree on branch `wp24-chamfer`. Commit with `robo-git
commit` in reviewable steps (strategy and coupons, app adapter, any shared
changes). Use `CARGO_BUILD_JOBS=8` and `CARGO_TARGET_DIR=$PWD/target`. Run
focused tests and `nix develop /home/gvickers/src/github.com/gardnervickers/chipwise
-c scripts/check.sh --fast`. Do not run the full suite. Do not push. Finish by
appending `## Status` (what passes, cold plan times, measured numbers against
thresholds, mutations and where they failed, shared-crate changes) and
`## Upstream gaps` to this brief.

## Status

Pass 2 merged the fetched `origin/main` at `3d31a80` into
`wp24-chamfer` in `837a038`. The local main reference subsequently advanced to
`de327d8`. This branch implements fixed-axis sharp-edge deburr alongside
modeled chamfers. It uses the imported design for part clearance and
registers a cutting-only removal authorization for each operation. The shank, holder, fixtures, and stock retain their clearance
rules. Posted replay attributes removal to its originating operation and
suppresses gouge reports only inside that operation's volumes.

The strategy constructs closed convex cells along selected, stock-ready
edges. Line cells use exact planes. Circle cells use mitred joins and a
chord bound of one quarter of the tessellation share, recorded on the
canonical path. The authorization includes a plane-distance tolerance band
of 0.055 mm at the 0.10 mm sample tolerance. Open chains reserve space at
their ends for the cutting footprint. Long isolated lines are checked in
shorter spans so an unresolved end can leave the interior available. The
part query checks subdivided cells against the cutter envelope, authorized
removal and original part.
An unresolved interval trims the piece. Fixed-axis sweeps bound the actual
chords, including the arc-to-chord deviation.

The recognizer reads the incident B-rep faces and uses the upward plane's
trim to determine the material side. It retains level straight and circular
edges on planar, cylindrical or conical walls. It records wall draft and
excludes concave turns and near-tangent breaks. The strategy uses draft
when locating the bevel's intersection with the wall and checking the
incoming stock.

The new sharp coupon selects a prepared straight edge on the original
unbeveled part. It planned in 1.034 ms cold from committed stock against a
100 ms gate. The modeled faced-boss coupon took 44.994 ms with the same
gate. The sharp-edge replay at 0.04 mm dexel pitch measured zero width
error against 0.10 mm, zero gouge outside the supplied volumes, and zero
collisions or rapids through stock. The same posted moves registered gouge
when replayed without the authorization. One and four Rayon threads
produced identical canonical paths and authorization volumes.

The earlier modeled bevel and obstruction coupons retain their independent
posted gates. The tip-radius mutation measured 0.320 mm width error
against 0.100 mm at (−1.12, −1.30, −0.16) mm. The reversed-side mutation
gouged 0.445477 mm against 0.180 mm near (−1.10, −0.80, −0.45) mm.
The unchecked adjacent wall produced 132 collision samples against zero.
Flattening the round cut arcs produced zero posted arcs against two.
The compound tilt kept canonical curves and agreed with the inverse
rotated upright result within `1e-8` mm.

### Cold planning

The `ci` profile uses four Rayon threads for sample timing. An operation
starts from its committed incoming snapshot in a fresh planner. The
timed interval excludes STEP import, target recognition, prior stock
commits, lowering and replay. Native dexel width probes use the samples'
0.10 mm job tolerance. The warning threshold is 250 ms and the hard
limit is 1,000 ms.

| Sample and run | Resolve (ms) | Link (ms) | Boundary mesh in resolve (ms) | Cold operation (ms) |
| --- | ---: | ---: | ---: | ---: |
| Bracket top, merge baseline | 416.755 | 711.285 | 27.912 | 1,130.796 |
| Bracket top, Pass 2 | 397.091 | 65.142 | 0 | 468.595 |
| Manifold, merge baseline | — | — | — | 0.106 |
| Manifold, Pass 2 | 827.648 | 21.419 | 0 | 853.431 |
| Mold, Pass 2 | 223.616 | 19.292 | 0 | 252.126 |
| Bracket bottom, Pass 2 | 12.536 | 2.244 | 0 | 17.539 |

The merge baseline skipped manifold chamfering before resolving passes.
Pass 2 moved link and envelope checks to the committed dexel model. The
manifold now spends most of its time certifying cuts against the part.
Bracket top, manifold and mold still exceed the 250 ms target. All four
operations passed the 1,000 ms gate in the recorded run.

| Sample | Maximum width error (mm) | Width probes | Posted cut arcs | Skip notes |
| --- | ---: | ---: | ---: | ---: |
| Bracket top, modeled bevel | 0.040000 | 172 | 4 | 2 |
| Manifold sharp edges | 0.092493 | 12 | 2 | 34 |
| Mold sharp edges | 0.093711 | 12 | 2 | 14 |
| Bracket bottom, selected sharp straight edge | 0.040000 | 63 | 0 | 2 |

The sample test validates canonical paths, lowers and posts LinuxCNC
programs, checks their decoded motion, measures the replayed stock and
renders setup sheets. All four results have zero measured gouge outside
authorization volumes, zero collisions and zero rapids through stock.
The bracket bottom setup selects a long, flat exterior edge on a wall
already on size after facing. It posts two lead arcs. The top setup still
exercises the bracket's modeled bevel and posted cut arcs. Sample details
are in [workbench-samples.json](../../acceptance/metrics/chamfer/workbench-samples.json).

### Verification

The requested fast script passed crate-layer and changed-file formatting
checks and logged 869 Rust passes. It stopped when the straight-boss
coupon took 152.713 ms against its 100 ms assertion. The same binary took
131.457 ms in a focused retry. Switching that coupon to the local stock
path made the full-feature chamfer rerun pass all 11 tests. Its
straight-boss plan took 18.133 ms. The final sample replay and the
cutting-only authorization regression also passed.

All six fast CAM acceptance cases passed separately, with zero failing
baseline changes. The frozen feeds fixtures passed. Python reported 2,070
passes and two 0.2-second native protocol timeouts. The focused rerun passed
the two original cases and timed out on a different protocol case.

The separately run remaining Rust targets passed all 213 tests.

### Shared changes

- `chipwise-geom` holds the closed convex authorization volumes and
  exposes analytic region clipping intervals for edge selection.
- `chipwise-contact` checks cutting against the original part and optional
  authorized cells. It supports bounded fixed-axis sweep chords. The
  contact path for scenes without authorization is unchanged.
- `chipwise-stockview` exposes a conservative stock enclosure and dexel
  exclusion queries for local swept cutter bands. This avoids materializing
  a committed boundary for the opted-in envelope and links.
- `chipwise-camcore` exposes the pattern's removal authorization through
  the standard initial selection context. It opts into local stock
  enclosure and link checks through explicit options and prefetches
  check-only Trim in deterministic order.
- `chipwise-gate` builds the operation's clearance scene with the pattern's
  authorization when requested. No G1 extension files changed.
- `chipwise-sim` scopes gouge classification to the responsible operation's
  removal authorization. `chipwise-camcheck` carries that authorization
  into canonical and decoded replay. `chipwise-cam-server` passes these
  volumes to Workbench replay in part coordinates.

## Upstream gaps

- Level ellipses and NURBS, freeform and toroidal walls, non-level edges,
  ambiguous or nonmanifold trim and wall axes oblique to the top normal
  remain outside this recognizer. Freeform edge deburring belongs to WP-43.
- The app requires physical avoid volumes so the linker can certify leads
  and transfers. The shared chart region clips selected cut geometry.
  Linker-wide chart-boundary avoidance still needs a shared certificate.
- The Workbench still needs native `tip_offset_mm` and per-pass width
  mappings and consumption of the location-bearing skip readouts.
  The Lab still needs a strategy case provider.
- Operation diagnostics and authorizations are retained in memory with the
  canonical result. The chamfer adapter bypasses the persistent path cache.

## Pass 2: sharp-edge deburr and plan speed (review findings)

Reviewer findings on pass 1:

1. **Sharp edges are not cut in the app.** The manifold (35 notes) and mold
   skip every sharp edge; only the bracket's modelled bevel is cut. Sharp
   edge deburr is the core of this package and must work on the manifold.
2. **Bracket cold plan is 984 ms**, 16 ms under the hard limit. "Well under
   1 s" was the requirement; target under 250 ms. Linking is 644 ms because
   `StockView::distance_source()` materializes a full committed boundary.
3. The branch is 7 commits behind `origin/main`.

Do:

0. `robo-git fetch origin main` and merge `origin/main` into this branch
   (no rebase); resolve conflicts.
1. **Authorized removal instead of a subtracted part.** Do not build a
   boolean part-minus-bevel. Step back: what the contact scene and the
   simulator need is "part penetration is a gouge except inside an
   authorized removal volume". Add that in the owning crates with the
   smallest behaviour-preserving change: an optional set of closed
   authorized-removal volumes (for chamfer, the chamfer cross-section
   triangle, plus the tolerance band, swept along each selected edge chain;
   lines exact, arcs tessellated within a stated chordal bound that is
   added to the error budget; capped and with mitred or rounded corner
   joins so adjacent edges leave no uncovered wedge). Part clearance in
   contact and gouge measurement in the simulator/replay ignore penetration
   inside those volumes and nowhere else; with no volumes, every existing
   result and byte is unchanged. If an existing mechanism already expresses
   this (stock-to-leave allowances, avoid/keep volumes, fixture classes),
   prefer it and explain. The verified chamfer width on sharp edges is then
   measured in the simulated stock as for modelled bevels. The coupon must
   include sharp edges cut through the app-shaped path (not only directly
   supplied bevel meshes).
2. **Edge classification.** Extend beyond level edges on axis-parallel
   walls and bore rims as far as the manifold and bracket need: any sharp
   convex edge whose chain lies in a plane normal to the tool axis, between
   a face whose normal is the tool axis and a wall (vertical or drafted,
   planar or cylindrical). List what remains unsupported.
3. **Plan speed.** Profile the bracket and manifold chamfer operations
   cold and report a stage table before and after. Replace the full
   boundary materialization on the link and envelope path with a local
   query (dexel exclusion along the swept link band, or a lazily built
   boundary limited to the operation's bounding region, cached per stock
   snapshot) in the owning crate, behaviour preserved for other operations.
   Gate: sample chamfer operations under 1 s cold each in the sample test,
   warn above 250 ms; target under 250 ms. Coupon fast test stays under
   100 ms cold.
4. End to end on bracket and manifold: sharp-edge chamfers cut, width within
   tolerance on sampled edges in the simulated stock, arcs posted, zero
   gouge outside authorized volumes, zero collisions, zero rapids through
   stock, setup sheet. Mold: whatever eligible edges it has, without error.
5. Rerun focused tests and `scripts/check.sh --fast`. Replace Status and
   update Upstream gaps; list every shared-crate change. Commit; do not
   push.
