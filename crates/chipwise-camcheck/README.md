# Chipwise CAM oracle harness

`chipwise-camcheck` runs A1 acceptance for canonical toolpaths. It combines
L1 structural validation, L2 analytic checks, L3 part-frame stock replay,
L4 posted replay, L5 differential checks, L6 mutation proofs and L7 rigid
replay. It depends only on lower-layer crates. Strategy crates can use it
as a development dependency.

## Strategy test

Start with a coupon when its part and setup match the strategy. Replace the
reference operation with the planner output while preserving the operation
ID and tool ID. Authored mutations identify canonical spans and items, so
write matching mutations for the planner's own output before claiming L6.

```rust,ignore
use chipwise_camcheck::{RunOptions, cases, run_case};

let mut case = cases().into_iter()
    .find(|case| case.id == "coupon/pocket-box/flat6")
    .ok_or("pocket coupon is unavailable")?;
let pocket = case.operations.iter_mut()
    .find(|op| op.path.op.0 == "rect-pocket")
    .ok_or("rectangular pocket operation is unavailable")?;
pocket.path = plan_rectangular_pocket(&case.part, &pocket.path.tool)?;
case.mutations = mutations_for_my_planner(&case)?;
let report = run_case(&case, &RunOptions {
    point_count: Some(planner_point_count),
    ..RunOptions::default()
})?;
assert!(report.passed, "{:#?}", report.gates);
```

Use `Case::from_mesh` for a new part. Supply an outward-wound tessellation
with stable `FaceId`s, its stock, resolved tool and fixture definitions,
operation paths, allowances and target face-set names. Analytic expectations
are optional. Add independent `Expected::surface`, `Expected::removed_volume`
or `Expected::custom` observations where the geometry has a known answer.
Custom probes receive a rigid map from their authored frame to the active
case frame.

Each operation is one canonical `Toolpath`. Order sets the simulator op
index, starting at zero. `ToolDefinition` pairs the canonical tool ID
with a controller number and resolved catalog geometry. Both replay and
clearance derive their dimensions from the simulator's catalog mapping.
That mapping conservatively uses the larger diameter of each holder
segment, so the clearance assembly uses the same cylindrical envelope.
Bullnose corners use the simulator's 32 inscribed frusta and an analytic
torus in clearance. Tapered endmills require a corresponding simulator
profile. Taps are replayed as cylindrical removal envelopes.

## Reference coupons

| ID | Reference motion and checks | Deliberate breaks |
| --- | --- | --- |
| `coupon/pocket-box/flat6` | Ø6 flat, prefinish and finish facing, helical entries, analytic contours and zigzag clearing of a rounded rectangle and a circle. Two floors at Z = −2 mm, named walls, closed-form removed volume, vise jaw clearance. | Missing pocket feed, traverse lowered into stock, negated 0.9 mm prefinish allowance, holder moved toward the tip. |
| `coupon/sphere-cap/ball6` | Ø6 ball, 2 mm raster stepover on a sphere of radius 9 mm and the surrounding plate. Plate crest from the closed form and cap crests from an independent swept-ball calculation. Target patches leave the sharp cap-to-plate ridge available for separate diagnosis. | Ball radius omitted from one pass and missing cutting feed. |
| `coupon/helical-groove/ball4` | Ø4 ball on a 15 mm long X-axis bar of radius 4 mm. A radial tool axis sweeps 1.5 turns in stock. Floor radius 2.8 mm and lead 10 mm are queried from stock. Five sections recover groove phase from depth-weighted circular moments across 96 rays per section. The tool includes its holder. | First turn dropped and radial tool axis reversed. |
| `coupon/turbine-blade/ball4` | Ø4 ball with a holder on a 70 mm upright airfoil. The chord tapers from 34 to 26 mm through 35° of twist. Authored rings replay the rectangular airfoil blank over a preformed root and platform in two vise jaws. | 0.75 mm work-offset shift and a rapid into the suction jaw. |

The pocket volume target is 694.604409 mm³. Its volume-scale spacing term
uses the plan-view and wall areas that contribute to dexel integration
error. Sphere crest probes leave the outer 0.2 mm plate edge in its own
face set, beyond the measurement patch, since transverse dexel projection
can miss grazing rays at a cylindrical silhouette.
Pocket and groove use a 0.05 mm case tolerance. Sphere uses 0.10 mm
for its strict penetration check at the fast pitch, where the transverse
projection error on the cap exceeded 0.075 mm.

The full tier repeats the pocket after a 90° X rotation and the sphere after
a 30° rotation about a non-principal axis. Cylinders transform exactly.
It checks matching gate decisions and compares scoped depths and crest
statistics within two pitches. Scoped volume uses that distance multiplied
by the area of the named mesh faces.
For an oblique box, the simulator receives its enclosing AABB. Compare only
targets whose stock neighbourhood and approaches are unaffected by extra
corner material. For the built-in transforms, the pocket remains a box and
the sphere uses a cylindrical blank. Case volume is always for the actual
replay blank.

The blade uses closed analytic sections and an approximate quarter-round
root blend made from in-plane offsets. Export the oracle tessellation
as binary STL with the CLI. The companion `cam/samples/make_turbine_blade.py`
lofts the same section equations when build123d is available.
The blade replays at 0.18 mm in Fast and 0.10 mm in Full. The standard
0.08 mm Full pitch would exceed the simulator's 64-million-voxel budget
on its blank. An explicit `RunOptions::spacing_mm` overrides the case pitch.

```sh
nix develop -c cargo run --release -p chipwise-camcheck -- stl \
  --case coupon/turbine-blade/ball4 --out target/blade/turbine-blade.stl
```

## Posted replay and cross-checks

L3 remains the default. Select L4 with a bundled machine profile name or a
path to a JSON or YAML profile. A TCP post and named case mounting are
optional. The default dialect is
`iso-tcp`. A full L4 run also tries the case's named mountings on the same
profile. An unreachable additional mounting has a failed transform report
with a `rigid/lowering` gate that includes the lowering diagnostic. Other
mountings still run.

```sh
nix develop -c cargo run --release -p chipwise-camcheck -- run \
  --level l4 --machine xyzac-table-table --setup side-90-x \
  --case coupon/pocket-box/flat6 --out ./reports

nix develop -c cargo run --release -p chipwise-camcheck -- post \
  --machine xyza-table --dialect linuxcnc-tcp \
  --case coupon/helical-groove/ball4 --out ./groove.ngc
```

The harness lowers the original part-frame paths with the selected
mounting, posts and verifies the NC text, then decodes that text through
the simulator and transforms the result back to the part frame. The
stock, fixtures, tool geometry, and gate definitions are shared with L3.
Collisions and gouge regions carry one-based NC lines and canonical
operation, span and item identifiers. A validation failure before
posting retains its canonical location.

When the profile defines collision bodies, L4 checks the independently
decoded TCP trace with the same machine chain used by lowering. The first
blocking finding identifies the pair of bodies or components and the physical
NC line.
The machine-body check uses the initial blank as a conservative bound on
in-process stock. The volumetric stock replay still checks cutter, shank and
holder contact against the material present at each move.

Coupons with an authored clearance or lead entry can start from neutral
rotary angles and exercise lowering's `Start` reposition. A coupon that
starts directly on a cut, such as the groove, assumes its first lowered
pose. The CLI post command writes the checked NC file for inspection.
Controller-managed tool changes and initial setup are recorded as
assumptions by the post. [TCP post contract](../chipwise-post/README.md#tcp-posts).

The L5 motion gates compare independently decoded TCP tip and axis
against `chipwise_sim::lowered::joint_moves` at corresponding move
fractions. The limit for tip error and axis error at the tool's assembly
lever is the post share. The L5 stock gates compare L4 removed volume,
leftover volume, and maximum leftover against L3 at the same pitch. The
positional limit is the post share plus twice the pitch. For volumes this
distance is multiplied by the target surface area.

Finishing cases can opt into `benchmark::Limits`. The benchmark gates
bound maximum gouge by the case tolerance and measure the area-weighted
mean positive deviation on each operation's target face sets using normal
ray probes at that operation's stock checkpoint. In addition to the
stock and fixture collision checks, the independent clearance sweep
checks the non-cutting assembly against the finished part mesh. A
`CuspTarget::AtMost` allows a crest limit plus a pitch allowance on a
single-valued patch without requiring an analytic crest model.

L4 calculates maximum part-frame axis change per decoded cut block and
unwrapped per-joint travel per canonical cut move, summing the physical
rotary travel of any decoded subdivisions. Its acceleration proxy is
the largest change between neighboring cut-block mean rotary velocities
divided by the time between their midpoints. It excludes leads, links and
dwell gaps. Explicit rewinds are counted across the lowered program.
These measurements detect large cutting-branch changes and unwinds in
the command stream. Nominal L4 cycle time comes from the decoder's
timing model, including event gaps. L3 cycle time uses canonical timing.

For Lab integrations, use `run_case_with_l4` with `L4Options` for measurements,
validation, gates and mutation witnesses. `posted::post_case` returns
the checked text, tool-change and item line ranges, and decoded-to-lowered
associations for downloading the NC file. `PostedCase::replay` exposes
swept paths and their physical NC lines for the overlay. `L4Options`
borrows the profile selection, dialect and setup. `RunOptions` remains `Copy`.

## Canonical replay

`sweep::motion` compiles the canonical program into timed `PoseMove`s.
`sweep::sweep` runs the shared simulator and fixed-fixture clearance. Feed
is tool-tip mm/min, or mm/rev times the active positive spindle rpm. Rapid
tip speed is 3,000 mm/min, and clearance or in-place rotations use a nominal
limit of 60 deg/s. Program time includes explicit dwell, nominal tool change
(2 s), spindle changes (1 s) and coolant changes (0.2 s). Stops contribute
zero modeled duration. L3 reports programmed duration and has no selected
controller acceleration profile.

- Lines keep exact endpoints and exact length. Analytic arcs and helices
  are chorded to one-quarter of case tolerance in mm. Timing uses analytic
  arc length.
- Simultaneous samples interpolate the tip on the chord and the tool axis
  on its shortest spherical arc. The adapter splits large angular moves
  at 90°; consecutive antipodal samples need an intermediate axis because
  the canonical rule does not identify a turning plane. The simulator adds
  its own finer changing-axis sweep subdivisions.
- Cycles expand to axial feed, staged return-plane travel, chip-break lift
  or full peck return and rapid re-entry, plus dwell when requested.
  Fine boring includes its oriented shift. L3 rigid tapping verifies its
  path and axial envelope; posted spindle synchronization belongs to L4.
- Reposition retracts to the requested plane, cylinder or sphere, traverses
  on the clearance side and approaches the destination. Cylindrical and
  spherical traverses are chorded outside the clearance surface.
- Tool-change, spindle, coolant and stop events add no geometric moves.
  Operations have independent initial poses. Encode an inter-operation
  traverse in the path that owns it when that traverse is part of the test.

Every move has a one-based simulator `line` indexing `Motion::origin`.
The source includes the stable operation ID, zero-based span, move, arriving
sample, hole or reposition leg, kind, canonical tags and emitted endpoint
poses. Simulator regions and collisions retain this source when available.
Uncut excess material has a spatial witness and possibly an operation target,
with no actual cutting move to attribute it to. Fixture checks use the
same cutter assembly and swept contact certificate on every move. An
unresolved clearance certificate fails the collision gate.

## Deviations and gates

Measurements use mm, mm/min, mm³, seconds and the part frame. L3 angular
rate is in deg/s. Recording fields and thresholds carry their units where
the schema supports a single unit.

| Field | Definition |
| --- | --- |
| `gouge_max_mm`, `gouge_volume_mm3` | Maximum signed-distance magnitude and native voxel volume of removed target material. For an operation, only its own attributed removal counts. |
| `leftover_max_mm`, `leftover_volume_mm3` | Maximum residual beyond allowance and voxel volume farther outside than allowance. Whole-case and final face-set summaries use zero allowance. Each operation is also measured at its own checkpoint, overall and on its requested face sets. |
| `leftover_p95_mm` | Area-weighted p95 of positive outward normal thickness beyond allowance. Uses deterministic stratified triangle samples, at most about 12,000 per scope. Final stock uses `ray_intervals`. Historical checkpoints use half-pitch occupancy samples and refine the local stock boundary with bisection. |
| `cusp_height_mm` | Map by face set with individual crests, mean, maximum, coverage, maximum pass gap and minimum signed thickness. A missing crest statistic is `null`. |
| `collisions`, `regions` | Ordered findings with replay time, component or error kind, location and provenance. A fixture has no affected stock volume. |
| `engagement_max_deg`, `engagement_p95_deg`, `axial_engagement_max_mm` | Leading cutter surface contact from decoded L4 feed motion against historical stock. The maximum values use resolved engaged samples. Angular p95 is weighted by the time represented by each resolved engaged sample, interpolating between the decoded replay segment endpoints. Cutting-intent feeds include leads, ramps and plunges. L3 and replays without resolved contact have `null` values. |
| `air_cut_fraction` | Estimated air time as a fraction of resolved decoded cutting-feed time. Segments with no dexel removal count as air. In other segments, path midpoints estimate the air interval. If removal has no detected contact, the segment is unresolved. All-air replays give `1`; replays with no resolved cutting-feed time have `null`. |
| `engagement_evidence` | Path sampling step, eligible, engaged, air, and unresolved times, and witnesses with physical NC lines and canonical operations and moves. Default path spacing is the replay pitch or 0.25 mm, whichever is larger. Ring spacing uses the replay pitch or 0.1 mm, whichever is larger. These observations depend on the stock grid and sampling density. Thin contact or brief transitions can fall between samples. |
| `removed_volume_mm3` | Analytic replay blank volume less integrated dexel remainder. Curved initial blanks can show a small integration residual. |
| `cycle_time_s`, `nominal_cycle_time_s`, `cycle_time_ratio` | L4 cycle time uses the decoder's achievable time, including motion and event gaps. L4 also reports the L3 nominal time and the achievable-to-nominal ratio when the nominal time is nonzero. L3 reports its canonical estimate in `cycle_time_s`. |
| `cycle_time_jerk_s` | Optional jerk-limited estimate from the machine profile for posted spline paths or benchmarks that request it. |
| `rotary_rate_max`, `joint_limit_margin`, `max_winding_deg`, `joint_velocity_warnings` | Peak angular rate (tool axis at L3 or physical rotary at L4), minimum joint travel margin, maximum absolute unwrapped angle by rotary joint, and count of decoder joint velocity warnings. The last three require L4. |
| `tolerance_used` | Canonical tolerance recorded per stage and per operation. |
| `point_count`, `sweep_move_count` | Caller-supplied planner count or `null`, and actual emitted replay count. |
| `sim_spacing_mm`, `timing.sim_time_s`, `timing.plan_time_s` | Requested dexel pitch ceiling and optional wall-clock replay and planning times. |
| `validation`, `expectations` | Structured L1 diagnostics and named analytic observations with witnesses. Replay is withheld after L1 failure, and the diagnostics are still in the report. |

The standard maximum spatial deviation is `tolerance_mm + 2 × spacing_mm`.
The default multiplier 2 rounds up the simulator's transverse projection
bound (0.707 pitches), half voxel diagonal (0.866 pitches), and changing-axis
midpoint allowance (at most about 0.25 pitches from its sweep subdivision).
The analytic probe and volume budgets can use smaller or unit-appropriate
coefficients. A volume coefficient is an area in mm² multiplied by pitch.
Separate terms cover tessellation, curve approximation and analytical
feature-specific error. The pitch bound does not guarantee discovery of
sub-pitch features or grazing contacts. Measure those at a finer pitch.
A baseline gates unexpected gouge, collisions, rapid-through-stock,
operation target excess, and the registered analytic and crest checks.
The benchmark selects which timing model to check against the case's time
limit. The nominal gate uses the canonical L3 clock. The blade benchmark
uses the achievable gate, which checks the decoded clock at L4. The
jerk-limited gate requires an L4 estimate from the machine profile.

The fast blade motion test checks the [L4 motion baseline][blade-motion]
for each profile and TCP dialect. The canonical stock report remains
the L3 comparison used by `scripts/acceptance.py`.

[blade-motion]: ../../cam/acceptance/metrics/reference/coupon/turbine-blade/ball4.motion.fast.baseline.json

### Inter-pass crests

`CuspSpec` names a chart and transect stations on a single-valued patch.
The path supplies the actual direction and adjacent pass crossings. On
each usable interval, the detector samples the reconstructed stock along
the surface normal and records its largest signed thickness. Uniform
area sampling measures coverage within the specified pass reach, and the
transects also measure the largest pass gap and minimum signed thickness.
The flat ball reference is `r - sqrt(r² - (s/2)²)`. The spherical reference
intersects the outward normal with the finite capsules swept by the
independent ball-centre polylines, using the segment and endpoint solutions.
The detector searches the independent target maximum over the same
interval. A crest passes within ±20% of that interval's target plus the
configured spacing term. Coverage must meet its minimum, gaps must stay
within the declared maximum, and penetration must stay above minus the
case tolerance. Use crests for terminal finishing operations because the
stock ray API currently reports final stock. The localized stepover test
omits a pass so only the interval with the doubled spacing gains a ridge.

### Circle-segment finishing

The barrel-plane, barrel-cylinder and barrel-sphere coupons model a plane,
a concave circular cylinder and a convex sphere. Each cut uses a conical
barrel with a 3.4 mm tip, 20 mm segment radius, 8° taper half-angle, 5.8 mm
contact-zone length and 6 mm flute. The policy places the middle of the
contact zone against the analytic surface and computes the stepover for a
0.040 mm crest. The stock oracle independently probes the swept dexel boundary
along the analytic normals at three transects. Both tiers use 0.020 mm pitch.
The height gate accepts a 20% model band plus 0.6 pitch for stock reconstruction.
The Ball4 comparison uses the exact circle-section geometry at the same crest
target. [Fast coupon metrics](../../cam/acceptance/metrics/barrel/coupons.fast.baseline.json)

| Coupon | Barrel stepover (mm) | Ball4 stepover (mm) | Ratio | Measured max crest (mm) |
| --- | ---: | ---: | ---: | ---: |
| Plane | 2.529822 | 0.795990 | 3.178× | 0.040000 |
| Concave cylinder | 3.265986 | 0.812722 | 4.019× | 0.050896 |
| Sphere | 2.190890 | 0.782781 | 2.799× | 0.050009 |

All three references measure zero gouge and collisions. Swapping pass and
cross directions on the cylinder leaves a 0.198378 mm crest. The deliberately
flatter barrel, oriented without the required concavity, gouges 0.043963 mm
against the 0.013 mm limit. Raising a middle track fails the crest check on
each coupon. The planning gate rejects a vertical-axis pose that brings the
tool's tip disc into contact outside the configured flank zone.

```sh
nix develop ~/src/github.com/gardnervickers/chipwise -c cargo test --locked --profile ci -p chipwise-gate --test plan barrel -- --nocapture
```

The turbine-blade comparison gives both finishes identical incoming stock.
The existing long-flute Ball4 clears the rectangular blank at 0.24 mm normal
offset before either finish starts. The short-flute conical barrel has a
35 mm segment radius and uses the tipward 16% point inside its flank contact
zone. The original blade limits stay in effect, including the 0.20 mm crest
target and 0.80 mm pass reach. The latter caps the model-derived stepover at
1.55 mm. Both finishing passes program 780 mm/min. An optional companion
uses the controlled contact diameter for spindle speed and feed, preserving
the surface speed and feed per tooth of Ball4 at 6000 rpm. The posted
comparison counts and times finishing motion separately from preparation.
Select the prepared barrel blade explicitly or open it in the Lab. Its full
blank replay runs outside the default Fast coupon corpus.

```sh
nix develop ~/src/github.com/gardnervickers/chipwise -c cargo run --locked --profile ci -p chipwise-camcheck -- run --tier fast --case coupon/turbine-blade/taper-barrel --baseline --out /tmp/camcheck-barrel-blade
```

```sh
nix develop ~/src/github.com/gardnervickers/chipwise -c cargo test --locked --profile ci -p chipwise-camcheck --lib blade_barrel_posted_comparison -- --ignored --nocapture
```

### Prove a gate can fail

A `Mutation` edits a separate clone of the case. Declare each required
`ExpectedFailure` by gate name and a `LocationWindow`. Set an operation,
span range, item range and part-frame box wherever the oracle has that
provenance. An omitted cut can have only a spatial or target-operation
witness. A mutation is successful when every required gate fails inside
its window and the unmodified reference passes. A validation failure, a
collision elsewhere or an abort cannot earn credit for an unrelated
expected gate. The result records all failed gates and all unsatisfied
contracts, including absent or mistakenly passing gates.

## CLI and JSON

```sh
nix develop -c cargo run -p chipwise-camcheck --release -- list
nix develop -c cargo run -p chipwise-camcheck --release -- run --tier fast --out /tmp/camcheck-wp05
nix develop -c cargo run -p chipwise-camcheck --release -- run --tier full --out /tmp/camcheck-wp05-full
nix develop -c cargo run -p chipwise-camcheck --release -- export --case coupon/pocket-box/flat6 --out /tmp/camcheck-lab
```

Fast uses 0.18 mm stock pitch and all three reference and mutation sets.
Full uses 0.08 mm stock pitch, the same mutations and both rigid cases.
Local optimized runs took 14–24 s for fast and about 107 s for full,
excluding compilation. Both timings include metrics and mutation checks.
`run` accepts repeated `--case ID`. It prints a summary, writes
`summary.json` and `<case id>.json` under `--out`, and exits nonzero if any
run fails. `export` writes `display.json`.

Case reports are schema version 2. Top-level keys are `schema_version`,
`case_id`, `tier`, `level`, `spacing_mm`, `metrics`, `validation`,
`gates`, `mutations`, `transforms`, `passed` and optional `timing`.
Gates have `name`, `metric`, `bound`, `value`, `limit`, `pass`, `location`.
The inclusive bound is `at_most` or `at_least`. A missing measurement or
limit fails the gate. A zero limit is a real threshold. Read `pass` directly
because rounding can make a failed measurement look equal to the limit.
Locations have `op_id`, `span`, `item`, `point_mm`. Unknown
coordinates or values are `null`. Each mutation has `kind`, `name`,
`failed_gates`, `checks`, `unexpected_passes`, `error` and `passed`.
Each check gives the expected gate and window, whether the gate failed
and whether the witness matched. Transform reports carry the additional
setup's name, metrics and gates, including L7 comparison gates.

Use `report.findings(&case)` with the original case and its unchanged
transforms. It returns the failed reference and rigid replay gates in report
order. Each `GateFinding` pairs the shared finding with the metric, bound
and replay identity. Canonical replay moves the part, so the inverse transform
returns each witness to the original part frame. Posted replay moves the
mounting and already reports in the original frame. Keep the replay identity
when grouping findings. The same gate can fail at the same point in several
replays. Use `report.mutation_findings()` separately to inspect deliberate
breaks. Neither API decides whether a job can be posted.

- **WP-07** can read `display.json` for part positions, triangle indices,
  face IDs, named face sets, stock, fixture meshes, tool records and the
  versioned canonical toolpath document. `sweep::sweep` exposes timed
  moves, origins and the simulator's playback volume without changing a
  baseline. Tool poses and findings share the display bundle's part frame.
- **WP-08** can use `CaseReport::baseline_json`, which removes `timing`.
  Quantized report floats use 0.000001 in their named units. Decisions
  are made before rounding. Program time is a stable motion measurement
  under `metrics`. Wall time and supplied plan time are in `timing`.
  Report output order follows operation order and sorted keys.
- **WP-09** can construct real-part cases directly with `Case::from_mesh`.
  The optional mold case is deferred. A preplanned canonical fixture or a
  corpus driver that supplies a canonical path fits the package dependency
  boundary.
- **WP-13** can fill engagement slots and provide sweep-time material
  removal attribution. Simulator follow-ups include timed ray intervals,
  per-operation allowance and scoped voxel witnesses in one deviation query,
  plus `MoveSource` on `PoseMove`. Toolpath can expose cycle lowering
  and the fine-bore azimuth helper. Contact can carry the nearest uncertain
  fixture witness in an unresolved certificate. No geometry-crate changes
  are required for these coupons.
