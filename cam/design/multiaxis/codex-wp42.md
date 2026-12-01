# WP-42 brief: swarf (flank) finishing

Read `cam/design/multiaxis/cam-library-plan.md` sections 3.5, 3.6, 5.x on
axis policies and admissible sets (search "Ruled", "Gouge check at a pose"),
6.2 (the Swarf row), 7.x test parts (developable walls, twisted ruled wall,
tapered-wall pocket), the S4 spike row, 8 (package rules, the WP-42 row) and
8A.3 to 8A.6, plus `cam/design/multiaxis/conventions.md`. Read
`crates/chipwise-camcore/README.md` (axis policies, `Ruled`/`RulingSource`,
`Pass::Poses`, selection, the pipeline stages and plan-time counters),
`crates/chipwise-ops-surface` (parallel and waterline: the current example
of a public, generalized strategy crate with Selection support),
`crates/chipwise-gate/README.md` and `tests/plan/{ruled,blade}.rs`, and
`crates/chipwise-camcheck/src/coupon/{blade,cone,mod}.rs`. This brief
narrows the plan.

## Goal

A swarf strategy in `crates/chipwise-ops-multiaxis` (currently a stub
whose description already says "swarf"), public library API documented and
usable from other crates, registered in the app next to the surface
strategies so it can be planned with the `next` engine.

1. **Input.** Either (a) selected faces (camcore `Selection`, same
   semantics as waterline/parallel: faces by id/name, with avoid/contain
   behaviour from WP-14d), from which the strategy extracts rulings: use an
   analytic ruled/developable hint (plane, cylinder, cone) where one exists,
   otherwise fit near-ruled rulings on the mesh between an upper and lower
   boundary; or (b) an explicit upper and lower guide curve pair. Rulings are
   sampled by arc length with synchronisation between the two curves (match
   by normalized arc length, refine so adjacent rulings do not cross, cap the
   segment length). Report and refuse faces that are not near-ruled within a
   stated tolerance, with the face and location.
2. **Positioning.** Initial pose: tool axis along the ruling, offset by the
   cutter radius along the mid-ruling normal (two-point offset, Liu 1995;
   for tapered/bull/ball cutters use the generic cutter profile so the flank
   is tangent, not the centreline). Then local refinement: adjust each pose
   within a small tilt range to minimise the maximum signed deviation of the
   cutter envelope from the surface along the flute, evaluated with the
   contact crate's gouge-at-a-pose query. Admissible set: the axis error must
   be zero after refinement (swarf is `Exact`), i.e. the refined axis is what
   gets posted, through camcore's `Ruled` policy or `Pass::Poses`, whichever
   keeps stages 4 to 6 (machine projection, smoothing, links) in force.
3. **Options.** Multiple depths along the ruling (axial step-down when the
   wall is taller than the usable flute, deepest last), radial stock-to-leave,
   max tool-axis fanning rate (deg per mm along the guide) with refusal or
   splitting when exceeded, max segment length, climb/conventional, and an
   optional floor offset so the tip stays above the wall's lower boundary by
   a set amount. Flute length and holder reach refusals with locations.
4. **Error report.** Per pass: max overcut, max undercut, and where, from
   the refinement's gouge evaluation; exposed in the plan result so the app
   can show predicted deviation before posting (plan risk row "Swarf error
   on twisted surfaces"). Record two-point vs refined error (spike S4).
5. **Generality.** No Z-up, three-axis or machine assumptions; axis comes
   from the rulings; machine limits come from the camcore machine
   projection stage. Deterministic, forbid unsafe, missing_docs, no panics
   on bad input, typed errors with locations.

## Targets and gates

- **Developable coupons** (new camcheck coupon or reuse `cone`): a plane
  wall tilted ~10 to 15°, a drafted wall coupon (a pocket or boss whose side
  walls have 5 to 10° draft, ruled faces from analytic hints), a cylinder
  and a cone wall. Deviation within tolerance (overcut and undercut ≤ the
  case tolerance), zero gouge on neighbouring faces, posted and simulated
  through the usual L4/L5 oracles on the generic 5-axis test profiles
  (`xyzac-table-table`, `xyzbc-head-table`, `xyzbc-head-head` where the
  gate already runs), both TCP dialects.
- **Twisted ruled coupon** with analytic rulings: report max overcut and
  undercut, two-point vs refined, and check it is inside the analytic bound
  for that twist; the refined error must not be worse than two-point.
- **Turbine blade flanks** (`coupon/turbine-blade/ball4` pressure and
  suction faces): swarf with a suitable flat or bull end mill (add a tool to
  the case if needed; flute long enough or use multiple depths). The blade
  surface is only near-ruled (twist plus taper): report predicted and
  simulated deviation honestly per face. Add a gate test in
  `crates/chipwise-gate/tests/plan/` that plans, posts and simulates it; if
  deviation exceeds the finishing tolerance, keep the test asserting the
  recorded numbers and say so, do not loosen tolerances.
- **Selection**: a test that selects one wall of the drafted coupon and
  cuts only that wall; avoid faces are not touched.
- **Mutations** (must be detected): axis not tilted along the rulings
  (vertical axis on a drafted wall) must gouge or fail the deviation gate;
  offset along the wrong normal must gouge; refinement disabled on the
  twisted coupon must report the larger two-point error.
- **Plan-time budget**: record plan time per case in the existing plan-time
  counters; add budget asserts (e.g. developable coupons < 1 s, blade flanks
  < 5 s in release) only under `CHIPWISE_ENFORCE_PLAN_BUDGET=1`, following
  the existing convention.
- Acceptance metric baselines under `cam/acceptance/metrics/` for the new
  cases, following the fast-tier conventions; explain every moved number in
  the commit message. Existing baselines must not move unless explained.

## Boundaries

`crates/chipwise-ops-multiaxis/**`; app registration in
`crates/chipwise-cam`/`chipwise-cam-server` following how ops-surface is
registered; new coupons in `crates/chipwise-camcheck/src/coupon/` and the
blade case only for an added tool/operation; gate tests; metric baselines;
`crates/layers.toml` if the new crate dependencies need it. Small,
documented additions to `chipwise-contact` or `chipwise-camcore` are
allowed only if a needed query is missing; do not change their existing
behaviour.

## Deliver

README for `chipwise-ops-multiaxis` (inputs, positioning, refinement,
options, error report, limits), app docs if user-visible. Commands with
results via `nix develop <repo> -c ...`: `cargo build --workspace --locked`;
tests for ops-multiaxis, camcore, contact, camcheck, gate; clippy
`--no-deps`; fmt; layers; then `scripts/check.sh --fast` (NOT the full
check.sh). Two to four commits on the current branch (do not push). Final
summary per target with the numbers: developable deviation, twisted
two-point vs refined, blade flank predicted/simulated deviation per face,
plan times, and mutation results.
