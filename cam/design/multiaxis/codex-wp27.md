# WP-27 brief: scallop (constant-cusp) finishing

Read `cam/design/multiaxis/cam-library-plan.md` sections 3.4, 5.9, 6.2
(Scallop row), 6.4 (tilted finishing) and 8 (rules, WP-27 row), and
`cam/design/multiaxis/spike-s1.md` in full: its recommendation decides the
design and lists the gates and open items this package inherits. Use the
WP-26 strategies as the model for structure, app registration, selection,
axis policies, tests and Lab cases: `crates/chipwise-ops-surface/src/
{parallel,waterline}*`, `crates/chipwise-cam/src/engine/next_surface.rs`,
`crates/chipwise-cam/src/engine/tests/surface.rs`, and
`cam/design/multiaxis/codex-wp26.md` (status and gaps).

## Goal

A scallop finishing strategy in `chipwise-ops-surface` (`src/scallop*`)
whose passes are level sets of a geodesic distance field on the working
surface, spaced for a requested cusp height, registered in the app as the
existing `scallop_finish` operation kind.

## Design (decided by S1)

1. **Working mesh.** Selective conforming subdivision of the region's
   triangles so no edge exceeds about one stepover (S1 open item 2: refine
   only where an edge exceeds the stepover, never blanket subdivision).
   Subdivision does not move the surface. If this belongs in
   `chipwise-geom` as a T1 operation per S1, add it there as a small,
   tested module (new file) and note it.
2. **Field.** Direct fast marching on the triangle mesh with bounded
   obtuse-angle unfolding, from the region boundary (outside-in) or from a
   seed (inside-out), per connected component. Optional isotropic weighted
   metric from the local effective cutter radius (S1: "weighted metric,
   two passes") so the spacing tracks `sqrt(8 h R r / (R + r))` with the
   swept-envelope effective radius under the active axis policy.
3. **Passes.** Extract level sets at the computed spacing as guide curves,
   optionally connected into a single spiral. Locate with the standard
   pipeline (contact, clearance, linker), exactly like waterline guides, so
   any camcore axis policy and projection works.
4. **Pre-solve checks** (S1 open item 4): seed reachability per component,
   non-manifold edges, coverage after extraction. A failure reports a
   machinist-facing reason, or falls back (S1 item 5) to slope-corrected
   constant stepover on a valid chart using the WP-26 parallel or waterline
   machinery, with the fallback recorded in the operation's notes.
5. **Seams** (S1 item 3): use CAD face provenance where the import has it;
   otherwise report unresolved seams rather than silently splitting fronts.

## Generality

Same rule as WP-26: any chart, any camcore axis policy (`Fixed` and
`LeadLean` tested), shared WP-14d Selection (target faces, containment,
slope and height, avoid zones), no machine-specific constants. The public
library API is usable directly by the blade benchmark.

## Acceptance

Standard gates (validate, lower, zero gouge beyond tolerance, zero
collisions, zero rapids through stock, scoped leftover, deterministic
posting) through the app chain, plus:

- Cusp, redefined per S1 item 1: measure inter-pass crests, coverage and
  penetration, not pointwise cusp. On the sphere and on a 45 degree plane,
  crest height within 20% of the request over the fitted area, where
  parallel would differ by about 40%. Coverage of the selected region at
  least 95%.
- Mold: the cavity region from S1 (faces 2, 6-8, 17-22 up to 50 degrees)
  plans, replays clean and covers the region, including face 8's floor.
- Blade: the turbine blade coupon (`crates/chipwise-camcheck/src/coupon/
  blade.rs`, gate tests in `crates/chipwise-gate/tests/plan/blade.rs`) with
  `LeadLean` on a 5-axis test profile. LeadLean on curved surfaces depends
  on WP-14e (`claude/project-thread-3ig0y4-e`), which is not on main yet;
  write these tests now and mark them `#[ignore = "needs WP-14e"]` if they
  fail only for that reason. The dispatcher will rebase when 14e lands.
- Mutations: uniform spacing instead of the cusp-derived spacing fails the
  crest gate on the sphere; skipping refinement fails coverage on mold face
  8.
- Plan-time budget: a timing test for the mold and the sphere with
  wall-clock budgets (mold scallop preview a few seconds; field plus guide
  stages well under 1 s), reported always and enforced only when
  `CHIPWISE_ENFORCE_PLAN_BUDGET=1` (follow the pattern in the contour tests
  on branch `origin/wp21-wear`: `enforce_plan_budget()`). Tell the
  dispatcher the test names so the integration lane's `TIMING_TESTS` list
  can include them.

## Owned paths

`crates/chipwise-ops-surface/src/scallop*` and its tests, the scallop
mapping in `crates/chipwise-cam/src/engine/` (new `next_scallop.rs` or an
addition to `next_surface.rs`) and the registry line, new camcheck coupons
(new files plus a line in `coupon/mod.rs`) and their Lab baselines, an
optional small `chipwise-geom` subdivision module, and this brief. Do not
edit camcore, contact, kinematics, post or sim. If you need something
there, record the gap.

## Process

Work on this branch. Commit in small, focused steps with `robo-git`; do not
push. Run cargo in `nix develop $HOME/src/github.com/gardnervickers/chipwise
-c ...` with `CARGO_BUILD_JOBS=8` and `CARGO_TARGET_DIR=<worktree>/target`.
Do not run workspace-wide `cargo fmt` (it rewrites `cam/vendor`); use
`cargo fmt -p <crate>`. Iterate with focused tests and finish with
`scripts/check.sh --fast` (not the full check). Append a `## Status`
section here: API, test results with numbers, plan times, gaps.

## Status

### Implementation and API

- `chipwise_geom::mesh::subdivide::subdivide` refines only over-limit edges,
  shares midpoints across incident facets, and preserves the input surface
  and CAD face IDs. Its triangle budget bounds growth on very fine requests.
- `chipwise_ops_surface::scallop::Scallop::new(&mesh, cusp_mm)` implements
  camcore's `Pattern`. `Source::OutsideIn` uses each component's boundary.
  `Source::InsideOut` accepts projected part-frame seeds. Callers can supply
  the operation's axis policy and optional `AxisEnv` through
  `with_cusp_metric`, choose uniform intrinsic spacing with
  `with_uniform_spacing`, or connect a single nested family with
  `with_spiral`. Passes start a half-step from the source. Guides use the
  operation's camcore projection, selection, contact, clearance and linker.
- The weighted mode marches once for the cross-feed direction and again
  with slowness derived from the signed surface and swept tool curvature.
  It supports ball and bull-nose cutters. Analytic surface hints supply
  curvature when available. Freeform meshes use a local fit to the
  tessellated normals. The mesh retains connectivity across a periodic
  chart seam. The planner checks each component for a source,
  rejects non-manifold edges, and samples the extracted guide coverage
  before contact. `diagnostics()` returns guide support overall and per
  CAD face, working triangle count, seam candidates, metric limits, and
  stage wall times.
- The production registry exposes `scallop_finish` with the fixed setup
  axis used by the app's other surface strategies. The adapter accepts
  `max_cusp_height_mm` and derives the equivalent nominal cusp from
  stepover when the cusp is omitted. Optional overrides `scallop_seeds`
  and `scallop_spiral` select setup-local XYZ seeds and spiral connection.
  The workbench readout includes coverage, and operation notes identify
  affected faces when seam identity is unresolved.

### Acceptance results

The sphere and 45° plane requested a 0.025 mm crest. The crest oracle
intersects independent surface-normal probes with the swept ball from
located cutting moves. Posted replay passed the standard validation,
lowering, gouge, collision, stock-rapid, scoped leftover and determinism
gates on both coupons.

| Control | Inter-pass crest range (mm) | Crests in ±20% | Swept coverage | Maximum penetration (mm) |
| --- | ---: | ---: | ---: | ---: |
| Sphere, 96 crests | 0.025011–0.025446 | 100% | 100% | 0.000371 |
| 45° plane, 64 crests | 0.025172–0.025298 | 100% | 99.89% | 0.000000 |
| Sphere with uniform spacing, 64 crests | 0.033861–0.034110 | 0% | 98.91% | 0.000528 |

The production registry planned an authored scallop finish in the app.
Planar LeadLean on an oblique chart passed posted replay with zero gouge
and 0.05143 mm scoped leftover. The Lab has fast and full baselines for
both analytic coupons.

The mold selected faces 2, 6–8 and 17–22 through 50°. A 1 mm ball with
a 0.060 mm cusp reached 99.93% of the selected cavity within a 0.25 mm
normal sweep window, including 99.80% of face 8. The full part was used
for contact and collision checks. With roughed floor stock, posted replay
passed with zero gouge and 0.10833 mm maximum floor leftover. In a separate
frozen face 8 control with a 6 mm ball and 0.010 mm cusp, skipping
refinement left all 34 original triangles at zero distance and reached
0.0% guide coverage. Selective refinement raised this to 98.1% on 6,998
triangles.

### Gaps

- The STEP planner mesh carries CAD face IDs and exact shared vertex
  connectivity. Tolerance stitching needs authoritative B-rep edge
  intervals. The mold run reported 95 exposed edges as potential seams.
  A failed field, extraction or coverage check returns a machinist-facing
  refusal. S1's chart fallback remains a follow-up.
- The 6 mm ball reached about 86% of the full selected cavity in the
  independent sweep. The cavity result above uses a cutter that fits the
  narrower blends. The fixed-axis mold replay uses a roughed remnant on
  face 8 and scopes the leftover check to it.
- The blade benchmark takes a preselected airfoil mesh because the
  shared face silhouette currently requires an orthogonal chart metric.
  Its intact replay test is ignored with `needs WP-14e`. Contact-dependent
  LeadLean fails to converge within four locates near
  `[9.732851, 2.654961, 2.896012]` mm on the 5-axis table-table profile.

### Plan times

Optimized CI profile, serial app tests, eight Rayon threads. The mold
timer starts after STEP import. The enforced run used
`CHIPWISE_ENFORCE_PLAN_BUDGET=1`.

| Dispatcher timing test | Field and guides (s) | Plan and link (s) | Budget (field and guides / total, s) |
| --- | ---: | ---: | ---: |
| `scallop_mold_preview_plan_budget` | 0.549 | 1.610 | 0.8 / 5.0 |
| `scallop_sphere_plan_budget_and_crest` | 0.154 | 4.195 | 0.5 / 5.0 |

The timings print whenever the tests run. Budget assertions apply only
when `CHIPWISE_ENFORCE_PLAN_BUDGET=1`.

### Verification

The focused Nix runs passed 3 subdivision tests, 14 scallop library tests
and 6 app tests. The blade test was the single ignored scallop app test.
Both new Lab coupons passed their focused fast and full baseline diffs.

### Mutations

Both registered scallop coupons replay two edits. Omitting the ball radius
on the innermost ring trips a coupon-level gouge limit with a witness on that
ring. Dropping an interior ring doubles one stepover interval and raises its
crest from about 0.026 mm to 0.105 mm on the plane and 0.108 mm on the sphere.
The swept-ball check locates the failure within 0.02 mm per coordinate of
the omitted ring's meridian probe in both fast and full reports.
