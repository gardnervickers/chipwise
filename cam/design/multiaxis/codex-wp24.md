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

This branch implements the fixed-axis strategy and registers `edge_chamfer`
in the production planner. The strategy consumes directed B-rep lines and
arcs, computes compensation from the cutter's conical meridian, and uses
geom2d for offsets. The planner checks the full assembly and submits the
checked pieces to `StandardLinker`. The app filters by incident B-rep face or
resolved target, reads committed stock, and publishes location-bearing skip
notes. The modeled-bevel adapter leaves a radial reserve of up to 0.04 mm at
the sample tolerance to account for STEP tessellation. Chamfer diagnostics
are cached in memory with their operation. The persistent path cache stores
no diagnostics, so this adapter bypasses it.

Ten focused strategy tests passed. The cold faced-boss test, with committed
incoming stock, took 15.805 ms against a 100 ms limit. The upright straight
boss, round boss, through hole, and radiused pocket each posted four cut arcs
and registered zero gouge, collisions, and rapids through stock. The round
boss took 115.250 ms with one Rayon thread. The through-hole and pocket plans
against committed stock took 273.743 and 410.096 ms. These timings measure
separate fixtures. The tests do not establish a combined coupon below 100 ms.
One- and four-thread canonical and posted bytes match on the upright coupons.

| Coupon | Maximum posted width error | Limit |
| --- | ---: | ---: |
| Straight and faced bosses | 0.000000 mm | 0.100000 mm |
| Round boss | 0.029030 mm | 0.100000 mm |
| Through hole | 0.042573 mm | 0.100000 mm |
| Radiused pocket | 0.045616 mm | 0.100000 mm |
| Compound tilt | 0.076642 mm | 0.100000 mm |

The 25° X then 40° Z fixture preserved the inverse-mapped cut coordinates
within `1e-8` mm and kept analytic canonical arcs. Lowering linearized the
arcs in the oblique controller plane. Tilted stock replay measured 0.015296 mm
of raw gouge at 0.04 mm dexel spacing, below the explicit 0.020000 mm raster
bound. Collisions and rapids through stock were zero.

| Mutation | Gate | Observed failure |
| --- | --- | --- |
| Offset at the tip radius | Width | 0.320000 mm against 0.100000 mm near (−1.12, −1.30, −0.16) mm |
| Reverse offset side | Gouge | 0.445477 mm against 0.180000 mm near (−1.10, −0.80, −0.45) mm |
| Skip assembly clearance | Adjacent obstruction | 132 collision samples against zero near (−0.20, −2.40, 0.51) mm |
| Flatten cut arcs | Posted cut arcs | Zero against a minimum of two |

App samples use a fresh planner and an enabled facing operation to commit
incoming stock before chamfering. They keep the 0.10 mm default job tolerance.
The bracket cuts the modeled bevel, posts four chamfer cut arcs, and passes
canonical validation, lowering, independent posted decode, simulation, and
setup-sheet checks. The final stock's maximum measured width error was
0.092332 mm across 24 probes at 0.25 mm spacing and a 0.35 mm gate. Gouge,
collisions, and rapids through stock all measured zero. The bracket skips two
edge portions where the incoming wall still needs preparation. The manifold
and mold return successful no-motion results with sharp-edge diagnostics.
Their recorded times are for skip decisions.

| Sample | Cold operation time | Outcome |
| --- | ---: | --- |
| Bracket | 983.536 ms | Cut, replay, and cold plan gate passed. |
| Manifold | 0.098 ms | 35 sharp-edge skip notes. |
| Mold | 0.042 ms | Three sharp-edge skip notes. |

The bracket exceeded the 250 ms warning threshold. The app uses clearance
links between disconnected pieces. The recorded run spent 337.299 ms resolving
passes and 644.221 ms linking. Committed stock boundary construction accounted
for 18.778 ms of resolve. An earlier run before the clearance-link change
took 1054.806 ms, and host load varied between runs. The recorded timing
has 16.464 ms of margin below the gate. These are fresh operation times,
excluding STEP import, recognition, preceding stock commits, lowering, and
posted replay.

The focused app tests also validate spot-drill feeds, incident-face target
resolution, and saved edge edits. `CHIPWISE_CHAMFER_SAMPLE_OUT` writes the
Workbench jobs and operation metrics. The compact coupon baselines and
sample measurements live under `cam/acceptance/metrics/chamfer/`.

The fast check passed crate layers, formatting, 365 Rust tests, and 2072
Python tests. All six fast CAM acceptance cases passed with zero failing
baseline changes. Subsequent adapter changes passed the focused app unit
tests and the cold sample replay.
The branch started on `6cb0e96`. The local `origin/main` reference advanced to
`3d31a80` during validation.

The shared-planning commit exposes the existing environment and linker to
callers that inspect resolved pieces before linking. The default pipeline
still calls the same finish step. The opt-in cutting lead mode checks each
outer endpoint in air, protects the retained part and fixtures over the
entire lead, and restricts stock engagement to cutting surfaces. Existing
link options serialize identically when the mode is off. No G1 extension
files changed.

## Upstream gaps

- Sharp-edge app deburring needs a retained boundary with the authorized
  bevel removed. The existing contact scene takes one complete part boundary
  and applies part clearance to all cutting bands. The simulator also needs
  the same independent retained target. The port-source bevel verification
  relies on height-dependent planar sections. The new contact API has no
  corresponding retained-section adapter. A geometry operation that builds
  a closed, capped bevel subtraction with an error bound, or a complete
  analytic boundary provider, would let the existing contact service use
  that target. The app currently skips sharp cuts, including the manifold's
  rims. The library coupons supply their retained bevel meshes directly.
  The app also inherits the recognizer's restrictions to level edges on
  axis-parallel walls and bore rims. General convex dihedral classification
  across other planar edge types remains open.
- The edge pattern makes local occupancy probes. The shared pipeline and
  linker still call `StockView::distance_source()` to certify the stock
  envelope and links. A committed nontrivial dexel snapshot materializes a
  full boundary for these queries, even with incoming-only linking. The
  stock and linker need a local swept-band certificate backed by dexel
  exclusion queries. Linking accounts for most of the bracket plan time.
- A chart avoid boundary constrains cut curves through the shared Selection
  region. Linker-wide avoidance is available for physical volumes. The app
  requires those volumes until the linker can also certify leads and links
  against chart boundaries. The source-face
  filter is applied before compensation so a free-side tip can lie outside
  the face silhouette. An explicit `TargetSilhouette` alongside that source
  filter currently projects the whole part.
- The Workbench pass-through for native `tip_offset_mm` and per-pass width
  needs parameter mappings. The strategy reports typed coordinates in the
  native outcome and readouts. Browser per-edge annotation still consumes
  legacy edge stop fields, and Lab registration still lacks a strategy case
  provider. This branch keeps the server changes to registry test expectations.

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
