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

### Pass 4 plan

Resolve the pending main merge and verify the rest, pencil, chamfer and
stock paths along with the operations panel. Run the unchanged timing gates
serially with four Rayon threads and record host load and CPU time. If
roughing remains above budget, profile the verified stages and reuse exact
batch and motion certificates where their inputs match. Finish with the
fast check on the frozen candidate.

### Pass 4 results

Merge `afdd20e9` integrates `a7578098`. Rest and pencil use main's
backend selection and shared part mesh. The standard gate supplies local
stock bounds when the link options request the scoped source. The app
retains typed refusals, the skipped-rest readouts, and the plan-keyed
stock cache. The operations panel retains the rest controls and exposes
catalog-supported boundaries and depth in the new geometry panel.

The merge built in the project Nix shell. Focused rest, pencil, chamfer,
stock, cache and workbench registration tests passed. Both changed
JavaScript modules passed `node --check` and 68 workbench unit tests
passed.

Main already batches the resolver's check-only poses and unresolved
chords. The fixed-axis rest job uses no orientation smoother. Its
`Smoothing` time measures chart-arc joins. The join pass now distributes
independent work, validates candidate geometry and selection, then sends
eligible joins through the same collision and gouge thresholds in main's
batch backend. Avoid-zone joins retain their ordered checks and witnesses.

The linker retains its station checks and rolling replay. For multi-motion
entries it first applies the existing swept stock enclosure or per-motion
stock checks, then batches the fixed-scene sweeps that still need proof.
The operation-scoped cache covers exact line endpoints and tool axis in an
immutable scene. A repeated line can reuse that certificate while still
checking the current stock snapshot. A planar level footprint alone
cannot certify the full assembly.

The timing gates ran one test at a time with four Rayon threads and
`CHIPWISE_ENFORCE_PLAN_BUDGET=1`. Operation wall and stage times are in
seconds. CPU includes the planning thread or the complete process as shown.

| Shallow mold roughing | Pattern | Clearance | Arc joins | Linking | Plan wall | Plan thread CPU | Process CPU | Load |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Merged baseline | 0.771 | 1.580 | 2.033 | 2.102 | 6.638 | 0.922 | 12.676 | 70.75 / 57.06 / 51.62 |
| Paired merged baseline | 1.807 | 2.647 | 2.602 | 3.462 | 10.856 | 1.186 | 14.628 | 72.25 / 72.75 / 62.38 |
| Paired batch trial | 1.392 | 2.886 | 0.837 | 3.297 | 8.679 | 1.425 | 14.953 | 72.15 / 72.73 / 62.60 |
| Frozen candidate | 3.727 | 4.809 | 2.076 | 7.086 | 18.149 | 1.511 | 15.247 | 124.03 / 93.20 / 71.78 |
| Frozen lighter repeat | 1.363 | 1.903 | 0.550 | 2.147 | 6.229 | 1.057 | 13.838 | 57.76 / 65.97 / 76.96 |

The paired batch trial showed shorter arc-join wall time. CPU demand was
similar. The frozen mold used 246 short stay-down transfers and 111
minimum-lift transfers, with 1,610 sweep or bound certificates in total.
Its six rolling stock commits took 4.759 s at load 124.03 / 93.20 / 71.78.
The frozen process CPU gives idealized four-worker estimates of 3.812 s
at the heavier load and 3.460 s at the lighter load above. The 3 s mold
gate remains open. No clearance, replay or timing threshold changed.

| Other frozen gates | Pattern | Clearance | Arc joins | Linking | Plan wall | Plan thread CPU | Process CPU | Load | Gate |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- | --- |
| Shallow mold finish | 1.121 | 0.091 | 0.002 | 2.231 | 3.507 | 0.387 | 1.126 | 129.09 / 95.83 / 72.99 | Missed 3 s |
| Draft-well mold pencil | 0.214 | 0.033 | <0.001 | 0.052 | 0.299 | 0.097 | 0.249 | 124.92 / 99.81 / 75.45 | Passed |
| In-process pocket | 0.373 | 0.542 | 0.023 | 1.006 | 1.964 | 0.441 | 1.543 | 124.92 / 99.81 / 75.45 | Missed 1 s |
| Rest finish coupon | 0.185 | 0.246 | 0.002 | 0.314 | 0.794 | 0.043 | 0.303 | 124.92 / 99.81 / 75.45 | Passed |
| Pencil coupon | 0.889 | 0.093 | 0.003 | 0.155 | 1.165 | 0.058 | 0.231 | 119.64 / 99.14 / 75.36 | Missed 1 s |
| Shallow mold finish, lighter repeat | 0.353 | 0.043 | 0.001 | 0.316 | 0.754 | 0.292 | 0.926 | 54.49 / 65.16 / 76.64 | Passed |
| Draft-well mold pencil, lighter repeat | 0.114 | 0.014 | <0.001 | 0.038 | 0.175 | 0.072 | 0.164 | 54.89 / 64.55 / 76.19 | Passed |
| In-process pocket, lighter repeat | 0.203 | 0.147 | 0.006 | 0.531 | 0.900 | 0.372 | 1.451 | 54.89 / 64.55 / 76.19 | Passed |
| Reference pocket, lighter repeat | 0.216 | 0.098 | 0.004 | 0.507 | 0.831 | 0.358 | 1.317 | 54.89 / 64.55 / 76.19 | Passed |
| Rest finish coupon, lighter repeat | 0.022 | 0.033 | <0.001 | 0.150 | 0.218 | 0.031 | 0.280 | 55.14 / 64.44 / 76.10 | Passed |
| Pencil coupon, lighter repeat | 0.109 | 0.018 | <0.001 | 0.014 | 0.141 | 0.061 | 0.247 | 55.14 / 64.44 / 76.10 | Passed |

The frozen roughing coupon test stopped at its in-process timing
assertion before timing the reference source. On the merged baseline,
shallow finish passed in 0.948 s at load 66.70 / 56.65 / 51.54. The pencil
coupon passed in 0.258 s at load 64.57 / 56.79 / 51.70. The lighter repeat
ran while the fast retry was in shared contact and gate tests. Only the
shallow mold roughing gate missed in that repeat.

Both frozen roughing coupon paths matched the merged baseline's canonical
bytes and passed independent replay. The generated tilted and avoid-zone
tests passed. The full draft-well chain posted 694,703 bytes and passed
independent replay with zero gouge, collisions and rapids through stock.
The R2 witnesses retained 0.008, 0.006 and 0.010 mm excess and the typed
unreachable query reported 9.814 mm³.

The first fast run hit the workbench contour setup-sheet test's STEP
upload timeout with four Rust test threads. The one-minute load was
above 130. The same test passed alone in 11.48 s at start load
95.40 / 113.91 / 103.90. The fast retry used one Rust test thread and the
same assertions and timeouts. It passed `scripts/check.sh --fast` with all
16 CAM cases and zero failing baseline comparisons, 2,072 Python tests,
and matching frozen feeds fixtures. Total check-step wall time was
2,688.82 s at start load 93.77 / 112.97 / 103.70 and exit load
21.07 / 36.10 / 57.38.

### Pass 3 plan

Merge main, then profile the shallow mold and roughing coupon. Reuse level
geometry across rings and constrain work to active residue slabs. Preserve
the stock and allowance gates when changing ring construction or order.
Count connector choices and certificates, and measure rolling stock replay
separately. Keep air-station, swept-clearance and independent replay checks.
Run the unchanged timing gates serially with four Rayon threads and record
load, stage wall time and planning-thread CPU time before the fast suite.

### Pass 3 results

Merged `origin/main` at `eff1d4af` in `5d1a514e`, retaining both swarf and
rest target resolution. The shallow mold profile attributed 22.250 s of its
22.602 s pattern stage to repeated absolute erosions at load
50.02 / 53.40 / 55.70. Clipping and appending the rings took 0.066 s at
the same load. The level solver already clipped stock to the residue bounds
plus tool reach and skipped empty stock sections before solving contact.

Generate levels in parallel and assign passes in the original level order.
Reuse each level's clipping index and erode the previous ring by one radial
step when its cumulative error and its boundary against the original front
fit the construction tolerance. Use the direct erosion when that check
fails or the candidate disappears. Keep radial and axial steps, the
allowance checks and the typed open-section fallback. Join clipped runs
across arbitrary seams and align closed seams with the prior cut endpoint.

Try the short transfer to a certified air-entry station before the
clearance-plane fallback. The separate ramp still has its station and swept
checks, and the transfer still checks stock, part and fixtures. A fixed-axis
batch may use a swept-band enclosure to certify stock clearance and falls
back to the existing motion-level checks when the enclosure is inconclusive.
The linker retries the original lead ordering if a preferred bare exit
cannot route a later connection. Rolling commits retain replay and collision
checks. Batching amortizes stock commits while the conservative snapshot
can certify motion. The same replay reuses projected sweep data and
untouched tile rays. Chart arc joining performs the same sweep checks only
where there are actual arc fragments to join.

The timing gates ran serially with `RAYON_NUM_THREADS=4` and
`CHIPWISE_ENFORCE_PLAN_BUDGET=1`. Times are in seconds. Each load average
applies to all measurements on its row.

| Operation | Pattern | Clearance | Smoothing | Linking | Other stages | Plan wall | Plan thread CPU | Process CPU | Load | Gate |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- | --- |
| Shallow mold rough | 1.384 | 1.659 | 0.926 | 1.908 | 0.121 | 6.050 | 1.176 | 14.340 | 51.14 / 50.59 / 51.05 | Missed 3 s |
| Shallow mold rough, lighter repeat | 1.158 | 1.810 | 1.086 | 1.778 | 0.159 | 6.041 | 1.185 | 14.676 | 21.20 / 35.04 / 47.51 | Missed 3 s |
| Shallow mold finish | 0.591 | 0.056 | 0.000 | 0.396 | 0.042 | 1.116 | 0.338 | 1.124 | 50.01 / 50.36 / 50.97 | Passed |
| Draft-well mold pencil | 0.221 | 0.017 | 0.000 | 0.073 | <0.001 | 0.333 | 0.150 | 0.361 | 52.64 / 50.84 / 51.10 | Passed |
| In-process pocket, first run | 0.155 | 0.126 | 0.013 | 0.334 | 0.005 | 0.634 | 0.285 | — | 37.52 / 40.46 / 49.01 | Passed |
| Reference pocket, first run | 0.156 | 0.067 | 0.006 | 0.465 | 0.004 | 0.700 | 0.330 | — | 37.52 / 40.46 / 49.01 | Passed |
| In-process pocket, loaded repeat | 0.348 | 0.180 | 0.047 | 1.653 | 0.030 | 2.259 | 0.425 | 1.530 | 52.43 / 50.82 / 51.10 | Missed 1 s |
| In-process pocket, lighter repeat | 0.154 | 0.131 | 0.012 | 0.496 | 0.007 | 0.800 | 0.405 | 1.504 | 21.20 / 35.04 / 47.51 | Passed |
| Reference pocket, lighter repeat | 0.190 | 0.087 | 0.007 | 0.456 | 0.005 | 0.745 | 0.372 | 1.409 | 21.43 / 34.85 / 47.39 | Passed |
| Rest finish coupon | 0.091 | 0.120 | 0.000 | 0.193 | 0.037 | 0.442 | 0.038 | 0.300 | 52.43 / 50.82 / 51.10 | Passed |
| Pencil coupon | 0.532 | 0.041 | 0.000 | 0.070 | 0.011 | 0.655 | 0.093 | 0.279 | 52.43 / 50.82 / 51.10 | Passed |

At load 51.14 / 50.59 / 51.05, the shallow mold accepted 246 short
stay-down transfers and 111 minimum-lift transfers after the initial
approach. Stay-down used 1,150 sweep or bound certificates, an average of
4.67 and a maximum of 9 per piece. Minimum-lift used 447, averaging 4.03 and
also peaking at 9. The total of 1,610 includes the start and final
withdrawal. Six rolling commits took 1.325 s at that load.

The mold's 1.176 s on the planning thread measures only that thread. At
the same load, dividing 14.340 s of process CPU by four workers gives an
idealized 3.585 s even before accounting for serial work or uneven
parallelism. The host was busy, and this measurement also leaves CPU work
to remove before claiming that the 3 s gate passes on an idle host. A
bounded round-join fitting experiment used 15.174 s of process CPU at
load 60.01 / 53.09 / 51.83 and was discarded.

The lighter repeat ran while the fast suite was in shared contact tests.
Both pocket paths passed. The shallow mold consumed similar wall time and
CPU despite the lower one-minute load.

A supplemental run pinned four workers to the least busy physical cores
sampled before each test. Those cores were only 47–53% idle at the mold
start and 8–9% idle at the pocket start. Pinning took 13.344 s for the mold
and 1.861 s for the in-process pocket at operation-report load
55.63 / 52.76 / 51.79. The mold pipeline used 1.262 s on the plan thread
and 14.480 s of process CPU at load 52.64 / 52.13 / 51.58. The pocket
used 0.413 s and 1.518 s at load 55.63 / 52.76 / 51.79.

Generated analytic, tilted and avoid-zone rest paths passed independent
posted replay. The in-process and reference pocket digests each matched
across one and four Rayon threads. The frozen four-operation draft-well
job posted 694,703 bytes and passed replay with zero gouge, collisions and
rapids through stock. The R2 witnesses retained 0.008, 0.006 and 0.010 mm
excess and the typed unreachable query reported 9.814 mm³.

The frozen candidate passed `scripts/check.sh --fast` in the project Nix
shell. The 16 CAM acceptance cases passed with zero failing baseline
comparisons. Python passed 2,072 tests, and the frozen feeds fixtures
matched. Total check-step wall time was 2,685.38 s, with load
55.63 / 52.76 / 51.79 at the start and 70.82 / 58.12 / 52.95 at exit.

### Pass 2 plan

Merge main and verify both operation registries. Profile the same mold
workloads with host load and stock-query costs. Use WP-24 swept-stock
certificates for rest operations, with a scoped query source for each
rolling snapshot and the global enclosure for clearance-plane moves.

Keep the nominal section where it closes within budget. Report an open
level with its chart height and part-frame location and continue other
levels. For mold blends wider than the pencil radius, find the crease
with a larger virtual contact probe and re-locate the real tool on the
fillet. Check that case on a 2 mm blend before replaying the mold chain.

Keep the existing allowance, engagement and motion gates. Add generated
tilted and avoid-zone replay, then check the full stock chain and timings.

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

At the end of pass 1, generated tilted roughing and rest-finishing replay
and generated avoid-zone replay for the three strategies remained open.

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

At the end of pass 1, the full mold chain, cavity-wide residue and
unreachable-volume verification, and the planning time gates remained open.

### Regression checks

`scripts/check.sh --fast` passed in the project Nix shell. The app
regression pass includes bracket wear profiling, manifold bottom facing
and the manifold plan-cache restart test. All nine fast CAM cases passed
with zero failing baseline comparisons. Python passed 2,072 tests and
the frozen feeds fixtures matched. The workbench operation module passed
`node --check` in the project shell.

### Pass 2 profile

Merged `origin/main` at `bb710d7`, including WP-24. The merged app built
and passed the generated rest coupons and production registry check.
The linker uses the full enclosure for supports and rapids, and scopes
the swept stock query cache to the resolved cuts plus assembly reach and
margin. Outside that scope the same stock snapshot answers the query
directly. The rolling linker takes a new cache after each successful
stock commit. A refused entry can trigger a commit of the accepted prefix
and a retry against its successor. Part, fixture, avoid, and stock replay
checks still run.

These four-thread runs use the same shallow mold cases as pass 1.
Times are seconds. The load column gives the 1, 5 and 15 minute averages
at the end of the operation.

| Mold operation | Pattern | Axis | Contact | Clearance | Selection | Smoothing | Linking | Validation | Total | Load |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Rough, pass 1 | 28.658 | 0.213 | 0.034 | 4.434 | <0.001 | 1.525 | 327.115 | 0.012 | 362.075 | 81.71 / 82.16 / 76.17 |
| Rough, local stock | 22.275 | 0.140 | 0.009 | 1.761 | 0.004 | 0.477 | 8.183 | 0.007 | 32.930 | 99.96 / 92.16 / 81.41 |
| Finish, pass 1 | 1.226 | 0.008 | 0.111 | 0.128 | <0.001 | 0 | 44.899 | 0.001 | 46.431 | 88.16 / 84.07 / 77.21 |
| Finish, local stock | 0.579 | <0.001 | 0.006 | 0.012 | <0.001 | 0 | 0.217 | <0.001 | 0.837 | 77.70 / 87.60 / 81.17 |
| Rough, final repeat | 18.725 | 0.257 | 0.005 | 1.492 | <0.001 | 1.241 | 7.852 | 0.008 | 29.666 | 47.20 / 52.90 / 67.02 |
| Finish, final repeat | 0.429 | 0.012 | 0.027 | 0.014 | <0.001 | 0 | 0.252 | <0.001 | 0.771 | 46.70 / 52.70 / 66.88 |
| Pencil, draft well | 0.066 | <0.001 | <0.001 | 0.010 | <0.001 | 0 | 0.031 | <0.001 | 0.123 | 42.98 / 51.53 / 66.26 |

Before scoping, the roughing linker built 24 stock boundary meshes,
accounting for 95.161 s at load 81.71 / 82.16 / 76.17. Rest finishing built
one mesh for 5.245 s at load 88.16 / 84.07 / 77.21. The finish CPU profile
spent 22% of samples in clearance solid support and distance alone. The
scoped runs built zero stock boundary meshes. Roughing recorded 40,793
cached certificate hits and finishing recorded 4,256. Pattern generation
is the largest stage in both scoped runs. A roughing CPU profile placed
32% of samples in the planar clipping kernel at load 65.41 / 80.85 / 79.24.
The enforced shallow finishing and draft-well pencil benchmarks passed
their 3 s and 2 s limits. Shallow roughing exceeded its 3 s limit on the
loaded host. All profile runs used the shared host under load.

The enforced generated coupon runs used four Rayon threads and one test at
a time. Rest finishing and pencil passed the 1 s limit and posted replay.
The roughing test stopped at its timing gate. Its separate replay passed.

| Generated coupon | Pattern (s) | Linking (s) | Plan (s) | Load |
| --- | ---: | ---: | ---: | --- |
| In-process rough | 0.471 | 1.418 | 2.146 | 77.77 / 83.25 / 80.65 |
| Rest finish | 0.220 | 0.230 | 0.634 | 77.77 / 83.25 / 80.65 |
| Pencil | 0.200 | 0.020 | 0.247 | 77.77 / 83.25 / 80.65 |
| In-process rough, final repeat | 0.574 | 0.659 | 1.493 | 36.44 / 39.73 / 49.88 |
| Rest finish, final repeat | 0.019 | 0.056 | 0.114 | 35.61 / 39.51 / 49.75 |
| Pencil, final repeat | 0.080 | 0.011 | 0.108 | 35.61 / 39.51 / 49.75 |

Open roughing levels use the contact-derived disk footprint at the sampled
axial slice. The pattern still clips centres against the contact solution.
If the recovered geometry has unresolved topology, only that level is
skipped and its chart Z and part-frame seam point appear in the typed note.
The new drafted-fillet coupon replays a 6 mm ball before tracing a 2 mm
blend with a 3 mm ball. The larger virtual probe identifies a supporting
pair, and the real ball is located and checked against remaining stock.

### Pass 2 mold and selection acceptance

The draft-well job opens the well with an 8 mm flat mill, follows with a
6 mm flat rest cut and a 6 mm ball rest finish, and pencils the R2 blend
with a job-local 3 mm long-reach ball. The bundled ball's wider shank
starts within the well. The four cuts planned and committed with fixtures
disabled. The LinuxCNC post emitted 757,806 bytes and all four operations
appeared in the setup sheet. The independent 0.25 mm whole-blank replay
measured zero gouge, collisions and rapids through stock.

A second independent replay sampled the selected R2 band at 0.04 mm pitch.
Excess at X = 26, 30 and 34 mm went from 0.376, 0.377 and 0.381 mm to
0.008, 0.006 and 0.010 mm. A fifth operation queried a wall-adjacent band
with an 8 mm cutter. Its typed skip reported 9.814 mm³ of unreachable
material at part-frame [27.07584, −29.46996, 35.42956] mm, with zero
additional cuts.

At load 36.49 / 52.50 / 67.68 the four operation times were 2.637 s,
7.475 s, 3.743 s and 0.127 s. The draft-well plan including commits took
16.989 s at that load. Same-face facet contacts had split the narrow
pencil path. The re-located fillet guide now replaces nearby fragments
that it covers and preserves traces for other residue.

The generated roughing and finishing paths passed independent posted
replay at the 25° X then 40° Z compound mounting and agreed with Z-up on
the retained-floor probes. The tests require physical B/C motion and run
the original analytic and motion gates. Separate compact fixtures also
regenerate roughing and finishing in a rotated native stock lattice at
that angle. Their 0.08 mm independent replays passed the full motion gates
and agreed with upright floor probes within 0.05 mm. The tighter blank
support used to propose an entry includes a contact-tolerance reserve,
capped by the existing stock AABB estimate. Candidate sweeps and air
station checks still certify the resulting motion. The tilted finish and
rough plans took 0.002 s and 0.536 s, with 0.000584 s and 0.015165 s in
linking, at load 35.58 / 40.02 / 50.69.

Each strategy passed a generated physical keep-out replay. The unguarded
control in each case failed both the fixture collision and protected-stock
gates. The canonical path digests matched at one and four Rayon threads.

### Pass 2 regression checks

The frozen candidate passed `scripts/check.sh --fast` in the project Nix
shell. All 11 fast CAM cases passed with zero failing baseline comparisons.
Python passed 2,072 tests and the frozen feeds fixtures matched. The
bracket contour and manifold restart regressions passed. The final mold
replay reproduced all three R2 witness measurements and the typed
unreachable volume.

### Hand-off merge

Merge `5fa4f846` integrates the pending main snapshot `2fde316d`. It keeps
the rest and pencil registrations, scoped batched link certificates, and
rolling replay alongside main's native hole clearance and stock checks.
The Nix build and 134 focused tests passed. The independent posted mold
replay found zero gouge, collisions, and rapids through stock. R2 blend
residue measured 0.006–0.010 mm, with 9.814 mm³ reported as unreachable.

`scripts/check.sh --fast` passed with 1,279 Rust tests, all 16 fast CAM
cases, zero failing baseline changes, and 2,072 Python tests. The frozen
feeds fixtures matched. The known shallow mold roughing timing gap remains
open from pass 4.

Follow-up merge `36aa7a4c` integrates `4c50ebb3` with rest and pencil in the shared selection panels and trim and access diagnostics preserved. Focused Rust and Node tests, posted mold replay, and `scripts/check.sh --fast` passed.

### Speed follow-up

The initial profile sampled open-mesh winding, Clipper offsets and dexel
history scans. The four-thread enforced run took 11.097 s of plan wall
time and 14.449 s of process CPU at exit load 76.66 / 80.82 / 74.42.

Rest roughing keeps a planar chart edge whole when the fixed-scene
assembly sweep, gouge sweep and continuous containment check certify it.
The resolver retains the dense trim stations when a whole-edge check is
inconclusive. Successful certificates apply to the original adjacent
poses and still require ordered pose selection. Fixed-axis sweep results
also cover their endpoint poses on open meshes. The mold went from
69,924 to 43,096 checked guide stations.

The pattern skips incremental offsets that have already exhausted the
existing approximation bound. The distance index and winding evaluation
use cheaper arithmetic for their common cases. Linking reuses the stock
support plane across Cartesian passes whose noncutting bands clear it,
with a scale-dependent roundoff reserve. Native stock queries use exact
live ray bounds where available. Each rolling commit still runs all
three dexel sweeps and reports the same removal and collision histories
in axis order.

Times are seconds. Load is the 1, 5 and 15 minute average at the end of
the operation. The mold wall time is the operation outcome used by the
gate. Contact includes the whole-edge certificates built before the
normal clearance pass.

| Case | Rayon | Pattern | Axis | Contact | Clearance | Arc joins | Linking | Validation | Plan wall | Thread CPU | Process CPU | Load |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Mold, paired baseline | 4 | 1.145 | 0.115 | 0.025 | 2.040 | 0.363 | 2.780 | 0.012 | 6.525 | 1.201 | 12.334 | 27.22 / 43.60 / 62.51 |
| Mold, passing | 4 | 0.702 | 0.067 | 0.260 | 0.337 | 0.265 | 0.961 | 0.006 | 2.615 | 0.588 | 7.259 | 29.37 / 40.71 / 60.03 |
| Mold, passing | 8 | 0.727 | 0.053 | 0.173 | 0.248 | 0.196 | 0.976 | 0.006 | 2.398 | 0.695 | 9.808 | 28.10 / 40.06 / 59.61 |
| Mold, slower repeat | 4 | 0.825 | 0.089 | 0.324 | 0.428 | 0.307 | 1.033 | 0.008 | 3.030 | 0.623 | 8.658 | 40.58 / 35.72 / 50.93 |
| In-process pocket | 4 | 0.134 | 0.004 | <0.001 | 0.070 | 0.002 | 0.250 | <0.001 | 0.461 | 0.221 | 0.970 | 29.37 / 40.71 / 60.03 |
| Reference pocket | 4 | 0.130 | 0.004 | <0.001 | 0.051 | 0.001 | 0.274 | <0.001 | 0.461 | 0.234 | 0.971 | 29.37 / 40.71 / 60.03 |
| Mold, merged main | 8 | 0.738 | 0.053 | 0.165 | 0.276 | 0.185 | 1.362 | 0.007 | 2.831 | 0.858 | 9.899 | 40.94 / 35.35 / 39.05 |
| In-process pocket, merged main | 4 | 0.169 | 0.005 | <0.001 | 0.166 | 0.015 | 0.582 | 0.001 | 0.938 | 0.315 | 1.275 | 40.94 / 35.35 / 39.05 |
| Reference pocket, merged main | 4 | 0.434 | 0.004 | <0.001 | 0.075 | 0.002 | 0.415 | 0.001 | 0.931 | 0.306 | 1.245 | 39.35 / 35.11 / 38.95 |

The passing four-thread mold plan used 41% less process CPU than the
paired baseline. It retained 246 short stay-down transfers and 111
minimum-lift transfers. Its six rolling stock commits took 0.627 s.
The 3 s mold and 1 s coupon budgets are unchanged. Some repeats under
shared-host contention exceeded them. After merging main at
`51161cbe`, the four-thread mold run took 6.748 s with 11.046 s of
process CPU at load 38.07 / 34.60 / 38.85. A lighter four-thread repeat
took 3.363 s and 8.600 s of process CPU at load 25.48 / 35.30 / 39.40.
The eight-thread mold and both four-thread coupon gates passed on the
merged tree.

The mold path has fewer subdivisions along certified edges. Its motion
SHA-256 matched at one, four and eight Rayon threads. Both roughing
coupons retained their canonical bytes and passed independent posted
replay. The draft-well chain also passed independent replay with zero
gouge, collisions and rapids through stock. All three blend witnesses
and the 9.814 mm³ unreachable residue measurement reproduced.
The extra shallow posted check stopped at the spindle readback gate.
The baseline shallow finishing replay reproduced the mismatch at the
same operation transition.

`scripts/check.sh --fast` passed on the merged tree with 1,141 Rust
tests, 19 CAM cases and zero failing baseline comparisons. The check
took 2,637.04 s at start load 58.04 / 44.53 / 41.95 and exit load
34.58 / 30.38 / 31.14. The CAM acceptance baselines needed no updates.

## Upstream gaps

- WP-22 can use the per-level centre region. The current radial spacing
  and stock-front sequence passed the sampled pocket engagement gate.
  A general engagement certificate for interrupted stock and arbitrary
  cutter profiles still needs the adaptive kernel. Levels whose
  contact-derived footprints cannot be constructed still need repaired
  input for coverage.
- The shallow mold and pocket timing gates remain sensitive to concurrent
  work on the shared host. Rolling native-grid replay and planar offset
  construction are still substantial costs on the mold.
- Rounded reference envelopes use finite contact probes. Volume notes
  measure incoming-stock components before applying the rounded reference
  mask. Exact component volumes for the reference-only source and
  equivalence for rounded reference cutters remain open.
- Larger oblique stock can still refuse contact topology or a checked
  entry or withdrawal. The release check projects the global stock AABB
  onto the tool axis, which can extend above the actual tilted blank and
  above the active flutes. A tighter certified axial enclosure could
  improve those cases. The full draft-well replay measures the selected
  machining band and its sampled R2 witnesses.
- The pencil tracer checks two witnesses at each located crossing.
  A contact API carrying multiple witnesses and a continuous crease
  refinement bound would help distinguish near ties from supported
  bitangencies along a curved tessellated crease.
