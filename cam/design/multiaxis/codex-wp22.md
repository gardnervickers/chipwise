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

## Status

WP-22 is implemented on `wp22` and registered in the native app. The
planner and posted replays run on the coupon and all three STEP samples.
The package is below landing acceptance because all cold plans exceed
their timing gates and full mold coverage remains open.

Pocket uses the same adaptive kernel as roughing. A fixed offset interval
controls the side cut on a straight wall. Islands, joins and committed
rest stock call for the same stock-aware step admission in both
strategies. Finishing uses the allowance-adjusted wall trace. Open
contours attempt a tangent approach from outside the incoming stock.
Enclosed components use a fitted 3° helix or an inset contour ramp in
a narrow ring. The first level-bottom lap establishes the cleared
footprint and is tagged as entry. Recovery uses the incremental search
at a reduced engagement aim. The shared linker checks explicit fed
retraces against previous exact cuts in execution order. The app
reuses its existing 0.35-diameter solid-entry envelope when resolving
a default stepdown. An authored stepdown takes precedence.

### Correctness and verification

The raster estimates load on the leading cutter semicircle from the
committed incoming section and the previously accepted sweeps at the
same depth. It uses signed samples with exact sweep queries near the
boundary. The centre-chord certificate uses signed distance to the
offset geometry and checks the full segment. Fixed-scene clearance and
posted replay are separate checks. Reported angular limits follow S2.
The catalog's 15% of diameter maps to a 45.573° aim and a 50.130°
replay limit with the 10% angular margin.

| Requirement | Result | Evidence |
| --- | --- | --- |
| 1. Levels | Pass on tested cases | The mold cut at model Z 32.8, 28.6, 24.4 and 23.160 mm from stock top 37.0 mm. The resolved stepdown was 4.2 mm. Bracket and manifold cut five and nine levels. The coupon cut at −0.650, −1.300 and −1.570 mm. The committed-facing coupon reduced the top from 4.0 to 2.6 mm and the schedule from three levels to two. |
| 2. Stock and allowance | Pass on tested sections | The app supplies the previous operation's committed stock through the chain. The level oracle verifies that facing changes the schedule and stock section. The server fixture-scope test generates roughing after facing and refuses it with a scoped cover fixture. The manifold cache test persisted all three paths, loaded them on restart without a write, and regenerated only the corrupt entry. The wall reserve uses the reported shadow construction error, contact construction tolerance and the tessellation budget share. |
| 3. Open edges and entry | Pass on tested cases | The mold's closest open-component launch was 6.616 mm from stock with a 6 mm tool radius. Posted replay found five enclosed ramps and zero entry violations. The upright and tilted pockets have both open and enclosed entry witnesses. |
| 4. Thin open bands | Pass on the mold | Zero cutting orbits of at least 300° with radius below the tool radius within 8 mm of the stock boundary. |
| 5. Post-entry engagement | Pass on sampled replay | Mold, bracket and manifold peaked at 50.0° against 50.130°. The upright pocket peaked at 73° and the tilted adaptive coupon at 72°, against 77°. The independent oracle reads a 70° side cut and a 180° full slot on the analytic load fixture. |
| 6. Wall following and leftover | Fail for complete mold coverage | All 516 +X wall probes and 132 step-wall probes preserved allowance and cleared within the budget. Upright coupon floor, outside floor and wall maximum leftover were 0.020, 0.000 and 0.030 mm against 0.250 mm. The drafted pocket measured 6.875 mm leftover against 0.800 mm. The two cavity masks retained 368.984 mm³, and the raster reported reachable residue on three levels. |
| 7. Radius and centre domain | Pass on tested chords | The mold measured 3.000017 mm minimum cut radius for a 6 mm radius tool. The coupon detected zero centre excursions and zero cut-radius violations at both orientations. Tight wall joins use checked fed links to separate cutting runs. Radius checks cover post-entry cuts. A fitted entry in a small cavity can have a smaller radius. |
| 8. Raster phase | Pass on tested shifts | Independent posted p95 changed by 0° across the fractional-cell translation, against 5°. A kernel test also exercises a wrapped chart with constant footprint stretch. |
| 9. Standard posted gates | Partial | All posted paths validated and lowered. Gouge, collisions and rapids through stock were zero on every sample. Canonical and posted coupon and mold bytes agreed at one and four Rayon threads. Full coverage remains open on the mold. |
| 10. Pocket | Implemented, acceptance incomplete | Open stock and an enclosed annulus with an island use the same level scheduler and wall offset. Coupon correctness gates passed in the upright and tilted runs. Timing, engagement MAE and air-cut fraction exceeded their gates. |
| 11. Mutations | Partial | See mutation evidence below. |

Safety-related geometric statements apply to the represented part and
stock. Section and shadow are sampled or faceted at their stated
resolutions. Oriented plane sections and the posed tool axis are in
the same part frame. Within a level only the ordered cut and entry
stamps update the raster. Failed candidates leave it unchanged.
Parallel checks reduce in original pass order. Planning bounds
the raster, motion count and number of levels and checks cancellation
between levels and during steering.

### Cold planning and quality

Wall times are seconds in the `ci` profile. Timing includes sections,
steering, entries, clearance and links. STEP import, posting and
independent replay are outside the timer. The pocket gate is 1 s,
bracket and manifold 3 s each, and mold 5 s.

| Case | Cold / limit, s | Profile, s | Peak / p95 / MAE, ° | Lifts / time, s |
| --- | ---: | --- | ---: | ---: |
| Pocket annulus | 4.240 / 1 | 2.061 pattern, 1.863 clearance, 0.313 linking | 73 / 65 / 41.51 | 5 / 2.032 |
| Tilted adaptive annulus | 9.419 / 1 | 2.618 pattern, 6.009 clearance, 0.787 linking | 72 / 65 / 41.02 | 5 / 3.173 |
| Bracket | 22.039 / 3 | 0.738 sections, 4.050 kernel, 17.120 other operation planning | 50 / 44 / 19.69 | 10 / 2.13 |
| Manifold | 36.783 / 3 | 0.633 sections, 9.840 kernel, 26.193 other operation planning | 50 / 43 / 20.13 | 21 / 6.06 |
| Mold | 55.717 / 5 | 0.385 sections, 4.737 kernel, 50.275 other operation planning | 50 / 44 / 14.00 | 9 / 1.871 |

Profile columns show wall time. CPU-time and peak-RSS measurements
remain open. The mold profile includes exact clearance-certificate reuse
for fed retraces. The earlier run took 252.650 s with 128,733 pattern poses.
The measured candidate posted 92,502 moves. Motion count and repeated
clearance over short chords account for most of the remaining work.
The bracket and manifold measurements were taken during integration
while the shared clearance changes were in progress. All measured times
remain above their gates.

Mold lifts passed the limits of 919 and 519.7 s. The coupon MAE gate is
22° and its air-cut gate is 20%. Measured air-cut fractions were
30.01% upright and 29.35% tilted. The mold's was 17.87%. Bracket and manifold measured 30.80% and
24.84% against their 35% limit. The
prototype targets for continuous outside loops and time-priced
stay-down routing remain incomplete. Posted cycle estimates were
5,282 s for bracket, 6,476 s for manifold and 3,686 s for mold. The planner uses exact retraces
within a pass and the shared linker between passes.

### Mutations

| Fault | Expected gate | Observed result |
| --- | --- | --- |
| Skip a scheduled level | Level schedule | The mutated level family omitted the middle level and failed the schedule gate. |
| Treat all edges as closed | Mold orbits and open entry | The mutated coupon omitted the outside component and failed the air-entry gate. The mold orbit mutation is still open. |
| Slot the recovery residue | Engagement | The synthetic straight recovery slot measured 180° and failed the independent peak gate. A full planner recovery-bypass mutation is still open. |
| Drop radial allowance | Allowance | Zeroing the radial allowance in the level family failed the analytic centre-domain gate against the original wall allowance. |
| Remove the minimum-radius join handling | Radius | The injected right-angle cutting join failed the radius gate at item 1. A full planner join-bypass mutation is still open. |

### Artifacts and remaining work

- Sample jobs, canonical plans, posted programs, replay summaries and
  setup sheets are under `target/wp22/{bracket,manifold,mold}/`.
  The mold directory also has `level-01.svg` through `level-04.svg`
  with cutting, linking and rapid motion. Coupon measurements are
  under `target/wp22/coupons/`. The recorded baselines are in
  `cam/acceptance/metrics/{adaptive,pocket}/`.
  `CHIPWISE_CAM_TIMINGS=1` prints section and kernel times by level,
  estimated section removal and the reachable-residue flag.
- Shared changes are separate commits. Geom unions clipped projected
  facets and bounds the outward repair of near-tangent contacts.
  Stockview exposes exact analytic-cylinder support for tilted
  withdrawal. Camcore certifies fed retraces and reuses their exact
  fixed-scene clearance certificates. Focused tests cover each change.
- The remaining timing work is chiefly in checked explicit motion.
  Shorter certified routes and lower motion counts are necessary for
  the landing limits. Reachable residue recovery and the last wall
  trace need broader cavity coverage. At the center of the spherical
  floor, the fixed flat cutter has a geometric lower bound of
  `14 − √(14² − 6²)` ≈ 1.351 mm before allowance. The drafted pocket
  witness is separate from that bound. The coverage
  oracle scopes both cavity floors below the top skin.
- The production family supports planar levels at a fixed orientation.
  Rotary integration needs a periodic region and section adapter,
  shell-aware physical contact and independent posted rotary replay.
  The app currently accepts whole-setup roughing targets. Selected
  containment and the legacy explicit zigzag strategy remain outside
  the registered adaptive and pocket implementation.
- Actual STEP deflection metadata is separate from the faceted
  construction reserve. Volumetric verification distinguishing wall,
  floor, inaccessible stock and prior facing remains incomplete on
  the full mold.
- `scripts/check.sh --fast` passed in the requested Nix shell with
  798 Rust tests, six CAM acceptance cases, zero failing baseline
  changes and 2,072 Python tests. The ignored WP-22 timing and posted
  gates ran separately and have the results above.
- The worktree started from `3a79881`. During the work `origin/main`
  advanced and picked up `cbfb664`, which also changes withdrawal checks.

## Round 2 (reviewer follow-up)

Round 1 is a solid correctness base but misses the landing gates by 4x to
11x on time, and the mold's drafted pocket leaves 6.875 mm against 0.8 mm.
Gardner's standing goal is extremely fast toolpath generation, so this round
is about speed first, without giving back any correctness gate.

1. **Rebase** onto current `origin/main` with `robo-git rebase`. Main now has
   camcore operation fingerprints (`c506ccd`, `9c4405f`) and other shared
   changes; the coarse stock bound fix is on `origin/claude/stock-coarse-bound`
   and will land soon (cherry-pick it if you hit the same refusal).
2. **Cut the motion count.** 92,502 posted moves on the mold is the root
   cost. Simplify each steered pass to tolerance before it leaves the pattern
   (Douglas-Peucker or arc fitting in chart space within the pattern's
   tolerance share, re-checked against the centre domain and the load
   estimate), and emit arcs where WP-14c's ChartPath carries them. Report the
   move count before and after; target at least 10x fewer.
3. **Certify once, not per chord.** Most "other operation planning" time is
   the pipeline re-checking fixed-scene clearance on short chords the kernel
   already certified against the exact centre domain. Give certified passes a
   way to carry that certificate (a per-pass swept-envelope bound or the
   centre-domain proof) so the pipeline checks a pass with one bounded query
   instead of per-chord queries. Keep it a small, tested camcore change in its
   own commit; the independent posted replay remains the safety net.
4. **Kernel time.** Profile the raster steering (4.7 s on the mold, 9.8 s on
   the manifold). Take the obvious wins: coarser raster where the load
   tolerance allows (state the bound), incremental signed-distance updates,
   parallel candidate evaluation with fixed-order reduction, tiling.
5. **Drafted pocket coverage.** Find why the mold's drafted pocket keeps
   6.875 mm and fix it (residue recovery and the final wall trace in enclosed
   cavities). The gate stays at the allowance plus budget.
6. Gates are unchanged: pocket coupon ≤ 1 s, bracket and manifold ≤ 3 s,
   mold ≤ 5 s cold in `ci` on this box. If you cannot reach them, get as close
   as possible and show the profile of what remains.
7. Close the open mutations (mold orbit with all edges closed, planner-level
   recovery bypass, planner-level join bypass).

Same rules: focused tests and `check.sh --fast`, `robo-git commit`, do not
push, append a "Round 2 status" section with a before/after table, and commit.

## Round 2 status

WP-22 is rebased onto `f976980`, including the camcore operation
fingerprints and the coarse stock bound fix (`c488e51`). The local branch
remains below landing acceptance on timing and mold cavity coverage.
WP-21's speed pass advanced `origin/main` to `5f3d062` during verification.
The results below are for the `f976980` rebase.

### Cold planning and posted motion

Times are wall seconds in the `ci` profile in the requested Nix shell with
`CHIPWISE_CAM_TIMINGS=1`. The STEP samples used four Rayon workers. The
coupon gates time and replay a one-worker plan and compare its bytes with
a four-worker plan. Planning includes stock sections, steering, entry,
clearance and linking. STEP import, posting and independent simulation are
outside the timer.

| Case | Round 1, s | Round 2, s | Limit, s | Round 2 profile, s |
| --- | ---: | ---: | ---: | --- |
| Pocket annulus | 4.240 | 2.188 | 1 | 1.629 pattern, 0.543 clearance, 0.012 linking |
| Tilted adaptive annulus | 9.419 | 2.920 | 1 | 1.577 pattern, 1.326 clearance, 0.013 linking |
| Bracket | 22.039 | 4.901 | 3 | 2.398 pattern, 2.173 clearance, 0.079 arc joining, 0.070 linking |
| Manifold | 36.783 | 7.825 | 3 | 4.026 pattern, 3.294 clearance, 0.188 arc joining, 0.120 linking |
| Mold | 55.717 | 13.697 | 5 | 1.824 pattern, 9.347 clearance, 2.054 arc joining, 0.129 linking |

The four-worker pipeline stages totaled 0.932 s on the upright pocket and
0.937 s on the tilted adaptive coupon. The official one-worker timing gates
still fail. Fixed-scene clearance and checking joined native arcs account for
11.401 s of the mold plan. Pattern and fixed-scene clearance account for most
of the bracket, manifold and coupon plans. Repeating the isolated sample plans
on the final base produced identical canonical bytes and took 6.027 s,
11.590 s and 18.200 s for bracket, manifold and mold under higher host load.
The default manifold job also exercised roughing after facing. That run
spent 29.7 s in the linker, including 21.3 s in two stock sweeps and 3.2 s
building the intervening stock boundary.

| Sample | Round 1 NC motion blocks | Round 2 NC motion blocks | Round 2 native arcs | Round 2 replay sweep moves |
| --- | ---: | ---: | ---: | ---: |
| Bracket | 112,144 | 95,085 | 182 | 101,687 |
| Manifold | 159,594 | 126,120 | 262 | 159,394 |
| Mold | 92,502 | 74,410 | 598 | 77,444 |

The mold posts 19.6% fewer motion blocks against the 10× reduction target.
The replay subdivides helical blocks for its sweep. Physical block and sweep
counts coincide for the Round 1 sample programs, which used linear motion.
Steered cuts compact along the same directed line to floating-point
precision, preserving the sweep, cutting order and load history. The merged
chord is checked against the exact centre domain and the resulting joins
against the original radius requirement. Retraces retain their source
vertices. Approximate fits of curved steered runs remain open because
moving the centre can change the stock seen by later cuts and links.
Planar descending entries use native `ChartPath` helices. The first flat
lap stays in the raster sweep and remains tagged as entry.

### Clearance and steering

Camcore checks fixed-axis explicit spans in groups of up to 64 chords and
0.75 mm of travel. The sum of chord lengths bounds displacement of every
point on the fixed-axis assembly. Unresolved groups use the prepared
combined checker and the original per-chord checks as needed for a precise
failure. The standard linker can reuse a certificate from the same
resolver invocation and fixed scene. Whole-assembly and remaining-stock
checks still govern the connectors. The linker independently reconstructs
flat-cut footprints for fed shortcuts at an exact shared depth with axis
±Z and zero stock margin. Each terminal disk is a previously cut station.
Every rectangle between them needs a covering prior cutting capsule.
Tilted paths use certified retraces. The shared linker preserves the
upstream feed-out rule and uses a single checked station when withdrawal
and approach meet at a numerically coincident lift position.

The Round 1 mold steering profile attributed roughly 25% of kernel CPU
samples to exact material queries, 12% to raster interpolation, and 20% to
distance norms. The signed raster now bounds fixed clearance per tile using
the centre distance ± the physical half-diagonal plus a roundoff bound.
Ordered blocks of prior capsules skip groups whose bound cannot improve a
material-distance query. The dense lattice remains at `min(R/22, 0.45 ×
stepover)`, with exact distance evaluation whenever bilinear interpolation
is within a physical half-cell diagonal of the zero contour. Load sampling
resolution and the engagement limit are preserved. Section and kernel work
runs in batches of up to four levels against the same committed incoming
stock, with one ordered sweep history per level. Results and first errors
are collected in scheduled depth order.

### Posted replay and coverage

All three STEP samples and the two primary coupons validated and lowered,
with zero gouge, collisions, and rapids through stock. Bracket, manifold
and mold cut at five, nine and four levels respectively, at a maximum
scheduled stepdown of 4.2 mm. At the 0.1 mm coupon replay pitch, the
worst floor or wall leftover was 0.031 mm against 0.250 mm across both
orientations. The centre-domain and cutting-radius checks reported zero
violations.

The mold's closest open launch was 6.616 mm from stock, with a 6 mm tool
radius. It had five enclosed entries, zero entry violations, zero small
orbits in the 8 mm outside band, and a 3.000017 mm minimum cut radius.
All 516 outside-wall probes and 132 step-wall probes passed. The
fractional phase coupon reported 65° p95 at both origins. The one- and
four-worker mold and coupon paths match in canonical and posted bytes.

| Case | Peak / p95 / MAE, ° | Air cut | Lifts / time, s | Posted cycle, s |
| --- | ---: | ---: | ---: | ---: |
| Pocket annulus | 73 / 65 / 41.37 | 28.53% | 4 / 1.257 | |
| Tilted adaptive annulus | 72 / 65 / 41.08 | 28.51% | 4 / 2.398 | |
| Bracket | 50 / 44 / 18.95 | 27.92% | 6 / 0.579 | 4,503.1 |
| Manifold | 49 / 43 / 19.94 | 26.30% | 13 / 1.103 | 5,278.5 |
| Mold | 50 / 44 / 14.37 | 18.20% | 6 / 0.579 | 3,499.9 |

Peak engagement passed the 77° coupon and 50.130° sample limits. The
coupon MAE and air-cut gates still fail at 22° and 20%. The samples pass
their 40% air-cut, 25° MAE and 5° p95 error limits. Mold lifts pass the
limits of 18 lifts and 4.0 s.

The drafted pocket's residual fell from 6.875 to 1.375 mm. A tiny helix
had opened a short footprint in the long narrow component, leaving much of
it out of reach of the next steered cut. The inset contour ramp opens the
length of the pocket. At its deepest reachable level, Z 24.4 mm, the
centre path spans about X 22.99 to 37.01 mm and the ramp drops from 7,801
chords to 42. At 0.8 mm above the drafted floor, the R2 floor fillet and
8° draft give a 6.17494 mm half-opening. This is smaller than the 6.3 mm
required by the tool and radial allowance. Analytic tangent fit requires
0.988 mm above that floor before adding the faceted reserve. The current
next level at Z 23.160 mm has no legal centre in the drafted pocket.

The worst cavity is now the spherical recess at 3.631 mm, near model
(29.875, 13.625, 32.625). The two masks retain 333.984 mm³, down from
368.984 mm³. Both cavities exceed the unchanged 0.8 mm maximum. Finer
axial levels could reduce the spherical terraces. The fixed flat cutter's
1.351 mm geometric floor limit and the drafted fit limit still exceed the
gate for this tool and allowance.

### Mutations and verification

- Changing every mold edge to closed refuses the full schedule at the
  exterior-only final level. The same classifier mutation on the first
  two levels produces a zero air-entry gap and 11 side orbits, which fail
  the independent geometry checks.
- Bypassing the production recovery step selection emits a legal-centre
  full slot. Independent stock replay measures 180° against a 49.5° cap.
- Bypassing the production wall-join check leaves a 0.176777 mm radius
  against the 0.75 mm minimum. The normal pass inserts checked fed motion
  at the join and meets the radius gate.
- The level omission and radial allowance mutations still fail the
  schedule and exact centre-domain gates respectively.
- The default manifold cache produced four paths and four writes. A
  restart reused the same bytes with zero writes. Truncating one entry
  regenerated only that path and kept the same plan bytes.
- The Workbench empty-program fixture uses published planner status when
  selecting operations to disable. The focused API test passed.
- `scripts/check.sh --fast` passed in the requested Nix shell with 873
  Rust tests, six CAM acceptance cases, zero failing baseline changes,
  and 2,072 Python tests. The log is
  `target/wp22/round2-corrected-check-fast.log`.

Sample jobs, posted programs, setup sheets, and per-level mold plots are
in `target/wp22/`. The Round 2 baselines under
`cam/acceptance/metrics/{adaptive,pocket}/` preserve failing gate statuses
and recorded limits. The ignored sample and coupon acceptance runners
report the remaining timing, coverage and coupon quality failures above.

## Round 3 (reviewer follow-up)

Round 2 cut planning time by about 4x and met the open-edge, orbit,
engagement, wall, level, radius and mutation gates. What blocks landing is
time (mold 13.7 s vs 5, manifold 7.8 vs 3, bracket 4.9 vs 3, coupons ~2-3 s
vs 1) and the stock commit after roughing (21 s of stock sweeps when a later
operation needs the roughed stock). Rebase onto `origin/main` first.

1. **Per-level 2D clearance certificate.** At a fixed-axis planar level the
   only fixed-scene question for a chord is whether every assembly band
   (cutter above the cut, shank, holder) stays clear of part and fixtures.
   Build once per level, for each distinct band radius and height range, the
   2D region of legal centres (part and fixture sections over that height
   range, offset by the band radius plus margin), intersect them, and certify
   a chord by exact 2D containment of the segment (or a pass by containment
   of its swept polyline). Fall back to the existing 3D check only where the
   2D certificate cannot decide. This should remove most of the 9.3 s on the
   mold. Small camcore hook in its own commit with tests, including a
   mutation where a holder band would hit a fixture.
2. **Stock commit of adaptive paths.** Profile `DexelStock::commit` on the
   roughing path (77k sweep moves) and make it fast: merge collinear moves
   for the sweep, batch moves per ray tile, skip rays the move's bounding box
   cannot touch, use the job's roughing budget for replay where that is what
   the consumer needs (state the bound). Target: under 1 s for the mold
   roughing commit. Keep results deterministic.
3. **Motion count.** Fit curved steered runs with arcs or a simplified
   polyline within the fitting share of the tolerance budget, then re-verify
   the whole level by the existing independent load replay and centre-domain
   check; accept the fit only if every gate still passes, otherwise keep the
   raw run. Report blocks before and after.
4. **Kernel and arc joining.** Profile the remaining pattern time and the
   2 s arc joining on the mold and take the obvious wins.
5. **Coverage gate semantics.** Measure cavity leftover against stock the
   tool can reach with the allowance (the reachability partition from S2's
   replay), and report unreachable volume separately as rest-machining work
   in the operation report. The drafted pocket's 6.17 mm half-opening
   against a 6.3 mm requirement and the spherical floor's 1.351 mm flat-tool
   bound are unreachable for this tool. Reachable residue must stay within
   allowance plus budget; that remains a hard gate.
6. Same timing gates. Same rules: focused tests and `check.sh --fast`,
   `robo-git commit`, do not push, append a "Round 3 status" with a
   round 1/2/3 table and the profile of whatever is still over budget.

## Round 3 status

WP-22 was rebased onto `origin/main` at `6cb0e96` before the changes below.
Main advanced again during verification. The mold meets its cold
planning gate. Bracket, manifold, the one-worker coupons, and the mold
stock commit still exceed their timing limits. Reachable mold residue
and coupon engagement quality still fail their gates.

### Cold planning and motion

Times are wall seconds in `ci`. The STEP samples ran with four Rayon
workers. The coupon timings use the one-worker runs from the posted
acceptance check. STEP import, posting, and independent replay are
outside the timer.

| Case | Round 1, s | Round 2, s | Round 3, s | Limit, s | Round 3 pipeline profile, s |
| --- | ---: | ---: | ---: | ---: | --- |
| Pocket annulus | 4.240 | 2.188 | 1.920 | 1 | 1.891 pattern, 0.016 clearance, 0.010 linking |
| Tilted adaptive annulus | 9.419 | 2.920 | 2.186 | 1 | 2.133 pattern, 0.028 clearance, 0.020 linking |
| Bracket | 22.039 | 4.901 | 3.504 | 3 | 2.375 pattern, 0.796 clearance, 0.031 arc joining, 0.103 linking |
| Manifold | 36.783 | 7.825 | 7.770 | 3 | 5.550 pattern, 1.730 clearance, 0.076 arc joining, 0.178 linking |
| Mold | 55.717 | 13.697 | 3.789 | 5 | 2.550 pattern, 0.680 clearance, 0.031 arc joining, 0.081 linking |

The pattern now skips square roots when the cached signed distance
already wins and reuses steering candidate storage. It keeps the same
lattice, engagement samples, and exact centre-domain certificate. The
manifold spends 5.550 s in pattern generation alone. Coupon clearance is
below 0.030 s and their remaining time is almost entirely pattern
generation. The four-worker upright and tilted coupon pipeline stages
totaled 0.552 s and 0.783 s respectively.

| Sample | Round 1 NC blocks | Round 2 NC blocks | Round 3 NC blocks | Round 3 replay sweep moves |
| --- | ---: | ---: | ---: | ---: |
| Bracket | 112,144 | 95,085 | 83,365 | 89,967 |
| Manifold | 159,594 | 126,120 | 92,394 | 125,668 |
| Mold | 92,502 | 74,410 | 68,026 | 71,060 |

The mold's 8.6% reduction from Round 2 comes from replacing pieces of
long fed retraces with strokes certified against the exact centre domain
and the preceding cutter footprints. The shared linker reconstructs
the footprint in execution order and certifies those strokes again.
Posted mold cycle time moved from 3,500 to 3,244 s.

The mold fitting trial simplified curved cutting runs with Douglas–Peucker
within the fitting share and certified the candidate chords against
the exact level domains. The trial posted 60,273 blocks and peaked at
50° against 50.130°. Full posted replay found 1,020 rapid-through-stock
collisions and a cutting radius below R/2. The production path keeps the
original cutting runs. The trial and its gate failures are saved under
`target/wp22/mold-fit-trial/`.

### Clearance and stock commit

For a fixed axis in an immutable scene, each distinct depth range reuses
projected obstacle triangles for the cutter, shank, holder, and other
assembly bands. A band can discard an obstacle entirely outside its
axial range. Otherwise it projects all facets above the lower bound,
which can overestimate the obstruction from geometry above the band. A
chord passes when its projected capsule is disjoint from every applicable
shadow. Short coaxial arcs and helices enlarge the capsule by a bound on
their chord deviation. The scene margin and a numerical guard are
included. For open STEP tessellations, continuous exterior bounds for
the 3D checker's burial probes cover the possible motion of those
probes. Unknown sources and inconclusive geometry use the 3D checks.
The certificate applies to the represented geometry. Stock and connector
clearance are checked separately by the linker.

The holder-height fixture mutation fails between clear stations. A second
mutation leaves the top face off a fixture that surrounds the tool. The
boundary projection alone separates the chord and the fixture walls.
The burial-probe check sends it to the 3D fallback, which refuses it.
Mold resolver work fell to 131 bounded 3D path queries and 70 reported
sweeps, with 17,489 chords certified by the planar path.

The dexel sweep bins motion by ray tile, shares transverse intersections
for Cartesian planar cylinders, and remembers proven empty axial
intervals within a tile. Duplicate cylindrical retraces retain the
first sweep's source and time. The original solver supplies all ray
intersections, including grazing cases. Motion and removal order are
deterministic. This keeps the shared stock grid at the job's tolerance,
since a later finishing operation can consume the same snapshot. The
mold pitch is bounded by `√2 × 0.100 mm`. The farthest transverse
projection onto a ray is 0.100 mm. General curved and tilted sweeps still use the
original motion compiler and ray solver.

On the mold, 71,934 lowered moves compile to 18,760 slabs. The
lower-contention repeat spent 0.013 s lowering and 1.929 s sweeping,
above the 1 s commit target. Ray grids X, Y, and Z took 0.608, 0.586,
and 0.588 s. Compilation took 0.015 s. The original-solver control
took 6.083 s sweeping the same 71,934 moves under the load of the
fast source suite. The optimized sweep took 6.341 s under concurrent
source testing and compilation. Both produced 48,262.103004 mm³ of
removal with zero collisions. The timing logs retain these separate
runs because host load differed.

### Posted replay and reachability

All three STEP jobs validated and lowered. Posted replay found zero
gouge, collisions, and rapids through stock on the production paths.
Peak / p95 engagement was 50° / 44° on bracket, 49° / 43° on manifold,
and 50° / 44° on mold. The four mold levels retain the air approach and
five enclosed entries. The closest air launch is 6.616 mm from stock
with a 6 mm cutter radius. There are zero small outside orbits, the
minimum cutting radius is 3.000017 mm, and all 516 outside-wall and 132
step-wall probes pass. The upright and tilted coupon peaks are 73° and
72° against 77°. Fractional-phase p95 remains 65° at both origins.
Coupon engagement MAE is 41.37° upright and 41.08° tilted against 22°,
with 28.53% and 28.51% air cutting against 20%.

The mold's posted acceptance report partitions the two cavity masks at
each 0.25 mm voxel using the union of legal cutter disks. The analytic
openings widen monotonically toward the top, and reachability uses
continuous tip depths and the authored radial allowance independently
of the planner's scheduled levels. The drafted half-opening at 0.8 mm
above the floor is 6.175 mm against the 6.3 mm fit requirement. The
spherical floor has a 1.351 mm geometric flat-tool bound even before
allowance. The replay reports 154.609 mm³ of unreachable rest-machining
stock separately from 179.375 mm³ of reachable residue. Reachable
leftover peaks at 3.631 mm in the spherical recess near
`(29.875, 13.625, 32.625)` and fails the 0.800 mm gate. The
volumetric report is specific to the two mold acceptance masks. Other
parts still need a generic reachability oracle for their operation reports.

The focused camcore checks and the dense tilted-stock clearance parity
check passed. The mold's canonical and posted bytes matched at one and
four Rayon workers. The production all-closed mutation still produced
11 small outside orbits and a zero air gap in the reduced schedule.
The coupon runs passed their fractional-phase, level-omission,
closed-edge, and radial-allowance checks. The faced-mold warm-cache
fixture now selects facing and finishing operations explicitly. Its
cache reuse and byte equality checks passed with that workload.

`scripts/check.sh --fast` passed in the requested Nix shell with 879
Rust tests, six CAM acceptance cases, zero failing baseline changes,
and 2,072 Python tests. The log is
`target/wp22/round3-check-fast-final.log`.

Sample jobs, plots, posted programs, reports, and logs are under
`target/wp22/`. The recorded gates and measurements are in
`cam/acceptance/metrics/{adaptive,pocket}/`.

## Round 4 (reviewer follow-up)

Round 3 brought the mold under its gate. Close out the rest; keep scope
tight. Rebase onto `origin/main` first.

1. **Reachable residue (hard gate).** The spherical recess keeps 3.631 mm of
   reachable stock near model (29.875, 13.625, 32.625) and 179 mm³ in total.
   Find why the kernel stops short of reachable stock there (stop reason,
   recovery reach, level schedule against the sphere) and clear it to
   allowance plus budget. Generalise the reachability oracle from the two
   mold masks to any part (legal-disk union per level against the replayed
   stock) so the operation report states reachable and unreachable leftover
   for every sample.
2. **Manifold pattern time.** 5.55 s of pattern on nine levels. Profile per
   level; run independent levels' kernels in parallel (all levels, not
   batches of four, with fixed-order reduction) where their incoming stock is
   the same, and remove whatever dominates. Gate: manifold and bracket at or
   under 3 s.
3. **Timing method.** Measure the coupons the same way as the samples (four
   Rayon workers, `ci`), keep the one-worker byte-equality check, and state
   both numbers. Gate stays 1 s.
4. **Stock commit.** Bring the mold roughing commit under 1 s if a clear win
   remains (for example parallel X/Y/Z ray grids, which are independent);
   otherwise report.
5. Coupon engagement MAE and air-cut quality: report; not a landing gate in
   this round.

Same rules. Append "Round 4 status" with the full timing table and the
reachable/unreachable leftover per sample, and commit.
