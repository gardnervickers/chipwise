# Brief: barrel (circle-segment) tools and curvature-matched 5-axis finishing

Source: research doc "Bleeding-edge CAM techniques for Chipwise", pick #4:
"Barrel and conical-barrel tools with curvature matching. The productivity
frontier in 5-axis finishing; our r(z) cutter profile already allows it."
Survey row: shipping in hyperMILL, ModuleWorks, Fusion; Bonnell et al. 2025
set per-line spindle speed from the effective diameter; expected est. 3–10x
wider stepover on flat-ish walls at equal scallop; needs a contact fast path
and a scallop model; plugs into `chipwise-cutter`, `chipwise-contact`, the
`LeadLean` policy. Plan: `cam/design/multiaxis/cam-library-plan.md` §3.4/3.5
curvature matching (principal axis method, Rao, Ismail and Bedi 1997;
multi-point machining, Warkentin et al. 2000), the barrel rows (search
"Barrel"), the cutter model section ("A cutter is a solid of revolution"),
§6.4 tilted finishing, 8/8A rules, and `conventions.md`.

## What exists (verify, do not rebuild)

`chipwise-cutter` already has `CutterShape::Barrel { form: BarrelForm }`
with `Tangent`, `Taper` and `Lens` forms built from line and arc profile
segments; `chipwise-contact` already locates against arbitrary profiles
including barrels (`locate/arc.rs`, tests in `locate_adaptive.rs`,
`locate_directional.rs`, `locate_analytic.rs`). Find out which layers do
not yet carry barrels end to end. Known gaps: `chipwise-tools::ToolKind` has
no barrel kind and `chipwise-cutter/src/from_tools.rs` cannot build one from
a catalog tool; `chipwise-sim/src/tool.rs` only knows flat, ball, bullnose,
drill, chamfer and tap; there is no curvature-matched axis policy and no
barrel scallop model. Also check feeds (`chipwise-feeds`, effective
diameter), the post's tool table/comments, the app tool editor/catalog
schema, Lab/camcheck tool serialization and the stock view.

## Goal

1. **Tool model end to end.** A catalog barrel tool kind (all three forms:
   tangent/oval, conical/taper, lens; fields: diameter at the tip, barrel
   (segment) radius, taper angle where applicable, contact-zone length,
   flute length, neck/shank) in `chipwise-tools` with validation and stable
   serialization (existing catalogs load unchanged), mapped to
   `CutterShape::Barrel` in `from_tools.rs`. The simulator's tool
   representation gains a general revolved profile (lines and arcs from the
   cutter `Profile`, or a barrel variant built from it) so dexel/stock
   removal, collision components (cutter/shank/holder) and Lab export are
   exact for barrels; existing tool kinds must simulate byte-identically.
2. **Contact fast path.** Profile the barrel locate on the blade and add an
   analytic fast path for the circle segment (the arc of radius R offset
   from the axis), keeping the general solver as the reference; a
   differential test over random poses against the general solver within
   tolerance; report the speedup.
3. **Curvature-matched axis policy** (`chipwise-camcore`, generic, a new
   `AxisPolicy`, e.g. `CurvatureMatched { cutter, pass_direction, .. }`).
   At each guide point, from the surface's principal curvatures and
   directions (from the mesh with analytic hints where available; add a
   robust local curvature estimate to `chipwise-geom` if missing), choose
   lead/lean so the barrel's effective cutting curve (the segment arc, seen
   in the normal plane across the pass) has curvature ≥ the surface
   curvature across the pass (no gouge) while being as flat as possible
   (widest strip), and contact stays inside the barrel's cutting zone
   (contact-point control: requested contact point on the segment, e.g. a
   fraction along it). Respects admissible sets and the collision-avoidance
   tilt, and can wrap with the new `Accessible` policy if present on main.
   Fallback to `LeadLean` semantics for ball/bull tools.
4. **Scallop model and stepover.** A cusp-height model for a tilted barrel
   (effective radius in the cross-pass normal plane, combined with surface
   curvature) used to derive stepover from a requested cusp height,
   validated against the simulator/cusp oracle on a plane, a cylinder and a
   doubly-curved coupon.
5. **Feeds.** Effective cutting diameter at the contact point feeds the
   spindle-speed/feed calculation (surface speed from effective diameter,
   per the Bonnell et al. approach) behind an option; default behaviour for
   existing tools unchanged.
6. **Blade finishing.** On `coupon/turbine-blade` add a barrel-tool finishing
   operation (conical or tangent barrel sized for the blade) using the
   curvature-matched policy on a 5-axis profile, posted and simulated
   through the existing oracles on `xyzac-table-table` and
   `xyzbc-head-table`, both TCP dialects. Report versus the ball4 lead/lean
   finish at the same cusp target: number of passes, stepover, path length,
   achievable cycle time (the joint-limited timing now on main), cusp
   height and coverage, gouge and collisions. Do not loosen tolerances or
   thresholds; record numbers honestly if a target is missed.

## Generality

No Z-up, no named machine (generic profiles only), no blade-specific code
in the policy. Forbid unsafe, missing_docs, no panics on bad input,
deterministic, typed errors with locations, cross-platform pure Rust.

## Tests and gates

- Tool round-trip: catalog JSON → `Cutter` → sim tool → Lab export for each
  barrel form; existing catalogs and tool kinds byte-identical.
- Sim: a barrel sweeping a plane at a known tilt leaves the analytic
  surface within tolerance; holder/shank collisions still detected.
- Contact: differential fast path vs general solver; existing contact tests
  unchanged.
- Policy: on a cylinder and a sphere coupon, the curvature-matched barrel
  achieves the requested cusp with a stepover ≥ 2x the ball's at the same
  cusp (report the ratio), zero gouge. Mutations that must fail: lean
  chosen with the barrel curvature below the surface curvature (gouge),
  contact outside the cutting zone (refusal or gate failure), wrong
  principal direction (cusp gate failure).
- Blade: gate test as in item 6 with the comparison table.
- Plan-time: record in counters; budget asserts only under
  `CHIPWISE_ENFORCE_PLAN_BUDGET=1` following the existing convention.
- Metric baselines under `cam/acceptance/metrics/` for new cases, fast tier;
  explain every moved number; existing baselines must not move.

## Boundaries

`chipwise-tools` model + validation, `chipwise-cutter/src/from_tools.rs`,
`chipwise-sim` tool representation, `chipwise-contact/src/locate*` fast
path, `chipwise-geom` curvature estimate if needed, `chipwise-camcore`
axis policy and scallop model, `chipwise-feeds` effective-diameter option,
app tool schema/editor wiring if tool kinds are enumerated there, camcheck
blade case + new coupons, gate tests, baselines, READMEs. Do not change
existing strategy behaviour.

## Deliver

READMEs (tool forms and parameters, curvature-matching semantics and
assumptions, scallop model and its limits). Commands with results via
`nix develop ~/src/github.com/gardnervickers/chipwise -c ...`:
`cargo build --workspace --locked`; tests for tools, cutter, contact, sim,
camcore, feeds, camcheck, gate, cam, cam-server; clippy `--no-deps`; fmt on
changed crates; layers; then `scripts/check.sh --fast` (NOT the full
check.sh). Two to four commits with robo-git on the current branch,
including this brief (do not push). Final summary with numbers: fast-path
speedup, stepover ratios on the coupons, blade comparison table, mutation
results.
