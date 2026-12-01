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
