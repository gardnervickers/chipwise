# WP-28 brief: rest machining and pencil finishing

Read `cam/design/multiaxis/cam-library-plan.md` sections 4, 5 (StockView,
contact engine, linker), 6.1 and 6.2 (the "Adaptive 3D roughing", "Pencil"
and "Rest finishing" rows and the standard gates), 7, 8 (rules, WP-25 and
WP-28 rows) and 8A, and `cam/design/multiaxis/conventions.md`. Read
`codex-wp26.md` (parallel and waterline: Status, Planning time and the WP-14d
Selection follow-up especially), `codex-in-process-stock.md` and
`codex-wp21.md` (Pass 2 plan speed). This package follows the same shape;
this brief narrows them.

## Goal

Three operation kinds on the new engine, registered in
`NextRegistry::production()` (`crates/chipwise-cam/src/engine.rs`) beside
facing, profile and the 3D finishing planners, replacing the "unavailable"
catalog entries in `crates/chipwise-cam/src/lib.rs` (`rest`, `restRough`,
`pencil`, plus `unavailable_operation_reason`):

1. **Rest roughing** (`rest_rough`): remove the material a previous, larger
   roughing tool could not reach, with a smaller tool, leaving the
   operation's allowance.
2. **Rest finishing** (`rest`): run a finishing pattern (parallel or
   waterline, the WP-26 code) only where leftover exceeds tolerance.
3. **Pencil** (`pencil`): trace concave creases and fillets with a ball
   smaller than the previous finishing tool, optionally with parallel offset
   passes on each side.

All three must work end to end in the app (plan, link, post, simulate, setup
sheet) on the **mold** sample, whose cavity keeps residue a large roughing
tool cannot reach, and must not regress the bracket and manifold.

## Leftover source (shared by all three)

The leftover is computed one of two ways, chosen by an operation field:

- **In-process stock (default).** The `StockView` the job chain supplies
  after the previous operations (`codex-in-process-stock.md`). Leftover is
  stock minus (part offset by allowance). Use `StockView::rest_regions` and
  local queries; do not mesh the full stock per operation.
- **Reference tool.** The user names a reference cutter (diameter, corner
  radius, and the allowance it left). Leftover is the region that cutter
  cannot reach, computed from the part alone (drop field / push-cutter loops
  of the reference cutter versus the part, from the contact engine), then
  intersected with the in-process stock when one exists so already-cleared
  areas are never re-cut. This is how a user says "rest after the 12 mm
  adaptive" without that operation having run.

Either way the output is a set of rest regions with per-region thickness;
regions thinner than the operation tolerance are dropped. Small regions are
merged or skipped by a minimum-volume threshold, reported in a typed note.

## Strategy requirements

1. **Rest roughing.** Constant-Z levels along the tool axis. At each level the
   cut region is (stock section at that level, local query) minus (part
   silhouette offset by tool radius plus allowance at that level, from the
   contact engine so any cutter shape is correct), restricted to the rest
   regions with an overlap. Clear each region with offset rings from the
   wall inward (arc-preserving geom2d offsets), with a bounded engagement
   (stepover as a fraction of diameter; no full-width cut except the entry,
   and entries ramp or helix inside existing clearance, never plunge into
   solid). Structure the per-level region computation as a function the WP-22
   adaptive kernel can later consume in place of the ring filler; do not
   depend on WP-22 code, which is not on main yet.
2. **Rest finishing.** Reuse the WP-26 parallel and waterline patterns,
   restricted to rest regions grown by an overlap distance (operation field).
   No pass runs in already-finished areas (air-cut gate: cutting length in
   regions with leftover at or below tolerance is under a stated fraction).
   Steep/shallow choice: waterline on steep rest regions, parallel on shallow,
   by a slope threshold, unless the user forces one.
3. **Pencil.** Detect concave creases as the locus where the ball touches the
   part at two separated contact points (bitangency), from the drop-cutter
   contact records over a fine grid in the chart (or the contact engine's
   equivalent query), then chain and trace them as passes. Each pass follows
   the crease with contact re-solved along it. Optional `offset_passes` on
   each side at a stepover. Trace creases only where the previous tool (or
   reference tool) left material: a crease whose fillet radius is at least
   the reference ball radius is skipped. `chipwise-geom::plane2d::medial`
   (`corners_below_radius`) is available for 2D candidate detection; prefer
   the 3D bitangency definition for the actual path.
4. **Selection.** WP-14d `Selection` via `job.selection()` and
   `PatternCtx::region`, as contour and WP-26 do: target faces restrict the
   rest regions and creases to those faces, boundaries clip them, avoid zones
   remove them and the path must not enter them. No second selection model.
5. **Axis.** Tool axis as a vector; each strategy works at a tilted fixed axis
   (25 degrees about X then 40 about Z) and agrees with Z-up on the coupons.
6. **Links.** `StandardLinker`, deterministic ordering by region then depth,
   stay-down links only through cleared stock and clear of the part.
7. **Errors.** Typed `PlanError`s with location, never panic. Unreachable
   residue (no clear pose for the smaller tool either) is reported as a typed
   note with part-frame coordinates and volume, not silently dropped.

## Owned paths

`crates/chipwise-ops-surface/src/{rest,rest_rough,pencil}*` (strategies),
`crates/chipwise-cam/src/engine/` (app adapters and registration),
`crates/chipwise-cam/src/{lib.rs,operation_targets.rs,operation_settings.rs}`
where the operation kinds and their fields are declared, matching server
draft/presentation mappings in `crates/chipwise-cam-server/src/` if field
names change, `crates/chipwise-camcheck` coupons and acceptance metrics under
`cam/acceptance/metrics/`. Shared crates (camcore, stockview, contact, geom)
only for narrow additions with their own tests; say why in the commit.

## Acceptance (oracle gates)

`chipwise-camcheck` coupons with the standard gates (valid path, lowering,
zero gouge, zero collisions, zero rapids through stock, deterministic bytes
across thread counts):

- **Rest roughing coupon.** A pocket with corner radii smaller than a first
  roughing tool, roughed first by that tool (real stock chain). After rest
  roughing with a smaller tool, leftover in the corners is at least the
  allowance and at most allowance plus a stated step bound; no cutting in
  areas the first tool already cleared beyond the air-cut fraction;
  engagement below the stated bound outside entries. Same result from the
  reference-tool source as from the in-process stock source (within
  tolerance).
- **Rest finishing coupon.** After a deliberately oversized ball finish, rest
  finishing brings leftover in the rest regions within tolerance and passes
  the air-cut gate.
- **Pencil coupon.** A known fillet smaller than the tool (and a sharp
  concave edge): the traced curve lies on the analytic bisector within
  tolerance and removes the leftover a larger ball left. A fillet larger than
  the reference ball yields no pencil pass.
- **Selection.** One target face restricts each strategy to that face; an
  avoid zone removes a region or crease and the path stays out of it.
- **Tilted axis** agrees with Z-up.
- **Mutations** that must fail at the expected gate: rest roughing ignoring
  the stock (air-cut gate), pencil offset by the ball radius (bisector gate),
  dropping the allowance (gouge/leftover gate).
- **Mold end to end** in the app with a large first roughing or finishing op
  then rest roughing, rest finishing and pencil with smaller tools: zero
  gouge and collisions on replay; residue in the cavity corners reduced to
  within tolerance where reachable; unreachable residue reported with its
  volume. Bracket and manifold unaffected (existing tests and metrics).
- **Plan-time budget.** Extend `crates/chipwise-cam/src/engine/tests/stock_timing.rs`
  (or an equivalent test) so cold plans of each new operation on the mold at
  default tolerance are timed and, when `CHIPWISE_ENFORCE_PLAN_BUDGET=1`, must
  stay within: rest roughing <= 3 s, rest finishing <= 3 s, pencil <= 2 s,
  coupons <= 1 s. Report `PlanTimings` stage breakdowns. Without the env var
  the test only reports.
- Regenerate acceptance metrics/baselines for the new strategies (fast tier
  within the conventions budget).

## Process

1. Read the documents above and the WP-26 and contour adapters; write a short
   plan into `## Status` below before coding.
2. Implement in reviewable commits (leftover source, then each strategy with
   its coupon, then app registration, then mold end to end, then budgets).
3. Run tools via `nix develop ~/src/github.com/gardnervickers/chipwise -c <cmd>`.
   Focused tests and type checks while working; finish with
   `scripts/check.sh --fast` (not the full suite). The machine is shared and
   loaded: measure timings with `CHIPWISE_ENFORCE_PLAN_BUDGET=1` and note the
   load average next to them.
4. Commit with clear messages. Do not push.
5. Append `## Status` (what landed, gates and timings) and `## Upstream gaps`
   (anything blocked on WP-22 adaptive, contact engine or stockview).

## Status

### Implementation plan

Build a shared residue query in the plane chart. Use incoming stock for
the material boundary and the reference cutter's contact envelope for the
optional additional mask. Keep thickness, volume and locations in the
residue result so strategies can account for skipped material.

Implement level regions and ring clearing, then reuse the WP-26 patterns
for localized finishing and trace ball bitangencies for pencil. Route
selection, clearance and linking through camcore. Verify each strategy on
analytic coupons before registering the app adapters. Then exercise the
mold stock chain through posting and independent replay, record timing
breakdowns and load, and run the fast acceptance checks.

### Implementation

The production registry and the workbench expose Rest Roughing, Rest
Finishing and Pencil Finishing. All three accept incoming stock or nominal
reference geometry and use the standard selection and linker. The app
publishes typed residue notes with part-frame locations, sampled volume and
maximum thickness. An empty generated pattern publishes a skipped outcome.

Rest roughing intersects the contact solver's free centre region with a
local stock section. The ring filler opens a radial cut along the
stock boundary before sweeping the protected wall, which was needed to
avoid full-width cutting in the pocket corner. The per-level region is
separate from the filler. Flat reference cutters use level accessibility
and cutter-radius dilation. Rounded reference cutters use sampled axial
contact searches.

Rest finishing clips WP-26 raster rows and waterline passes against local
residue, with a slope split in automatic mode. Pencil brackets changes in
the winning ball contact and checks two separated surface witnesses before
joining grid crossings. It re-locates optional offset passes and checks
their residue eligibility. Containment uses the shared area modes. A
boundary-only trace is refused because following the loop can leave the
rest region. Physical keep-outs are checked by the shared linker.

The scoped stock query retains the stock lattice and clips its index
ranges before classifying components. Pipeline support-plane queries read
the stock enclosure without forcing a boundary mesh. Detailed linking
still uses the shared stock distance source.

### Coupon verification

The planner-generated pocket, channel finishing and pencil paths passed
canonical validation, lowering, and independent posted replay. The pocket
passed the allowance, air-cut and 130° sampled engagement gates. The
finishing coupon passed its floor probes and air-cut gate on one selected
face. The flat reference and real-stock roughing paths both passed replay
and agreed on floor thickness within 0.05 mm. The pencil coupon passed
the 0.015 mm analytic bisector gate. The strategy tests cover a sharp edge,
a 0.3 mm fillet and a fillet larger than the reference ball. A tilted
pencil strategy test selects one face and checks the traced bisector in the
tool chart.

The Lab baselines independently replay handwritten reference paths for the
three cases. The fast and fine tiers passed with zero gouge, collisions and
rapids through stock. The reference programs also passed posted replay
with the 25° X then 40° Z mounting. Reference reports were identical at
one and four Rayon threads. The angular engagement sampler compares
heights at 0.001 mm resolution to account for tilted-post rounding. The
independent floor probe checks allowance. The ignore-stock roughing mutation
measured 78.1% air cutting against a 25% bound, the redundant finish raster
measured 25.9% against 20%, the allowance mutation missed the floor allowance
by 0.141 mm, and the pencil-shift mutation missed the bisector by 0.700 mm.

Generated tilted roughing and rest-finishing replay and generated
avoid-zone replay for the three strategies remain acceptance gaps.

### Mold and plan-time gates

The generated in-process paths had identical SHA-256 digests at one and
four Rayon threads. The four-thread enforced coupon run exceeded the
1 s per-operation budgets. Times include pattern, contact, clearance,
linking and canonical validation.

| Generated coupon | Plan (s) | Linking (s) | Load average (1 / 5 / 15 min) |
| --- | ---: | ---: | --- |
| Rest roughing | 7.792 | 7.066 | 109.62 / 102.76 / 87.04 |
| Rest finishing | 4.177 | 3.976 | 113.15 / 103.33 / 87.14 |
| Pencil | 2.129 | 1.281 | 111.60 / 102.86 / 86.90 |

With the default 0.1 mm tolerance and fixtures disabled, the production
registry planned and committed a shallow mold rest-finishing path after a
6 mm ball waterline.
The LinuxCNC post emitted 171,105 bytes. Independent replay at 0.25 mm
pitch measured zero gouge, collisions and rapids through stock. Both
operations appeared in the setup sheet. The measured
rest operation took 31.693 s at load averages 47.46 / 63.60 / 64.54.
`PlanTimings` recorded 372 ms pattern, 23 ms axis, 51 ms contact,
65 ms clearance and 31,100 ms linking. The cold preview including the
prefix took 33.496 s. The incoming stock boundary mesh cost 3.907 s inside
linking. The later enforced run planned the same workload in 54.061 s at
load averages 108.84 / 97.87 / 91.40. Linking accounted for 53.404 s
and the cold preview including the prefix took 56.567 s.

An earlier run refused roughing during planar offset construction after
17.811 s at load averages 57.66 / 66.95 / 65.61. Computing each ring offset
from the original section passed the generated roughing coupon in both
stock modes. The mold rerun reached an open nominal part section at
Z = 34.85 mm and refused roughing after 40.005 s at load averages
98.44 / 94.61 / 90.01. The pattern stage consumed 39.984 s. The cold
preview including the prefix took 43.759 s.

The section probe measured a 0.00686 mm open seam at that level. A
0.0075 mm weld closed it within the 0.03 mm tessellation allowance.
The planner now retries open sections with a larger weld bounded by
that stage's budget. The generated pocket passed with identical path
digests for both stock sources after the change. The mold roughing plan
then succeeded after 348.286 s at load averages 60.78 / 90.07 / 92.52.
The dominant stages were linking at 317.845 s, pattern at 23.351 s and
clearance at 4.588 s. The cold preview including the prefix took 351.564 s.
An independent app run committed the same roughing workload and replayed
the 4,025,119-byte LinuxCNC program at 0.25 mm pitch. It measured zero
gouge, collisions and rapids through stock. Both operations appeared in
the setup sheet.

The shallow pencil probe took 0.646 s at 46.62 / 63.16 / 64.39 and produced
no cut. The probe used a 1.5 mm ball radius, smaller than the drafted
pocket's 2 mm floor fillet. The open-ledge run selected a separate
large-ball parallel predecessor, which was refused. Pencil then found no
continuous cutting motion. Its attempt took 0.272 s at load averages
91.51 / 98.62 / 93.00. The cold preview took 524.119 s, including the
refused predecessor. Neither pencil run qualified for the 2 s gate.
An alternate 6 mm flat roughing predecessor for the same ledge was
refused at Z = 31.55 mm. The nominal section there has an open seam of
0.04474 mm that remains open at the 0.03 mm tessellation limit.

The full mold chain, cavity-wide residue and unreachable-volume
verification, and the required planning times remain open.

### Regression checks

`scripts/check.sh --fast` passed in the project Nix shell. The app
regression pass includes bracket wear profiling, manifold bottom facing
and the manifold plan-cache restart test. All nine fast CAM cases passed
with zero failing baseline comparisons. Python passed 2,072 tests and
the frozen feeds fixtures matched. The workbench operation module passed
`node --check` in the project shell.

## Upstream gaps

- WP-22 can use the per-level centre region. The current radial spacing
  and stock-front sequence passed the sampled pocket engagement gate.
  A general engagement certificate for interrupted stock and arbitrary
  cutter profiles still needs the adaptive kernel. Part sections with
  open seams beyond the tessellation budget require repaired input or a
  contact-derived material footprint that avoids the section dependency.
- Detailed linker clearance still contours the full incoming snapshot.
  Native-pitch local volume and section queries avoid that cost during
  pattern generation. A local stock distance source is needed for
  detailed clearance without a full contour.
- Rounded reference envelopes use finite contact probes. Volume notes
  measure incoming-stock components before applying the rounded reference
  mask. Exact component volumes for the reference-only source and
  equivalence for rounded reference cutters remain open.
- The pencil tracer checks two witnesses at each located crossing.
  A contact API carrying multiple witnesses and a continuous crease
  refinement bound would help distinguish near ties from supported
  bitangencies along a curved tessellated crease.
