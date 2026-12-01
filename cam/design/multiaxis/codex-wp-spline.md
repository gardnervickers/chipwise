# Canonical spline spans and jerk-limited cycle time

## Semantics and invariants

`Span::Spline` carries one regular clamped cubic B-spline knot interval with
unit weights, equivalent to a cubic Bézier. The four controls are part-frame
tip positions in mm. The first and last are the exact endpoints. Each endpoint
control edge has positive projection along the endpoint chord and the middle
edge has nonnegative projection. The derivative has positive chord projection
throughout the interval. Longer curves can be represented with consecutive
spans. Position continuity and the usual span boundary axis checks still apply.
The entire span carries one fixed tool axis, move kind, feed and tag. An axis
change belongs in a separate span. Wear transitions require a linear lead.

An independent span keeps the control polygon distinct from a sequence of pose
samples. Sampling would conflate controls, which usually lie off the path,
with path positions. It would also obscure which feed and tag govern an entire
curve. One unit-weight cubic covers the cases needed here and maps directly to
LinuxCNC's G5 command. This schema has no variable weights or interior knots.

Evaluation uses de Casteljau interpolation. The control hull bounds the curve.
The chord and control polygon bound the arc length from below and above.
Adaptive subdivision refines both bounds. For fallback, each dyadic interval
compares the cubic with a degree-elevated line at equal parameter. The convex
hull of their difference bounds deviation in both directions. The allocated
tessellation share, a floating-point reserve, and a finite subdivision budget
govern acceptance. Failure returns an error at the canonical source.

Correctness requires preserving the tip direction, motion intent, provenance,
and each stage's tolerance allocation through execution order. A fixed rotary
assignment makes the carriage mapping affine, so the mapped hull bounds the
native curve in carriage space. Lowering checks every fallback block and records
whether the full native hull fits with the post rounding reserve. An unsupported
native case uses the already-checked chords. The bounds are conservative and may
cause a native downgrade even when the curve itself would fit.

Availability comes from the fallback and the existing connector choices when a
spline candidate fails clearance. The machine profiles and timing gates are
independent of geometry admission. The model is deterministic given the same
input and executable. Timing is an estimate of a single sequential NC program;
the model assumes independent evaluation of operations and no concurrent machine
activity.

## Status

- Version 2 toolpath documents carry splines. Existing documents without
  splines retain their version 1 encoding. The CAM core fingerprint version
  advances because link and canonical output semantics changed. Server plan
  caching also incorporates the build source fingerprint.
- Lowering keeps analytic intent keyed by operation and source alongside the
  fallback motion. All its chords retain item index zero and the span tag.
  Canonical sweep, stock commit, cusp checks, and previews consume bounded
  chords. Lab's machine view uses the lowered segments. LinuxCNC posted replay
  retains the decoded cubic, with independent control-point checks against
  intent before simulation.
- Feed assignment handles spline feed and spindle state by move kind. The
  standard linker can propose a fixed-axis, tangent-matched spline for an
  eligible stay-down connection. It uses swept clearance checks and otherwise
  continues with the existing link choices. Both the producer and native post
  are opt-in.

| TCP dialect | Native command | Eligibility | Other splines |
| --- | --- | --- | --- |
| LinuxCNC | `G5` | Explicitly enabled, XYZ with fixed tool orientation, work-frame XY (G17), G94 feed, G61 exact path, compensation off and verified travel | Checked G1 chords for fed motion |
| ISO TCP (angle or vector output) | — | — | Checked fallback |

LinuxCNC uses I/J offsets from the start and P/Q offsets from the end. The
interpreter uses four unit-weight controls at order four. G5.1 and G5.2/G5.3
are outside this implementation. After quantization the post checks regularity
and rejects nearly parallel tangent pairs at the sixteen intervals used by
LinuxCNC 2.9’s biarc conversion. Command readback and simulation establish the
interpreted geometry only. They do not validate physical execution or the controller's interpolation
error. [G5 documentation](https://www.linuxcnc.org/docs/html/gcode/g-code.html#gcode:g5),
[interpreter source](https://github.com/LinuxCNC/linuxcnc/blob/2.9/src/emc/rs274ngc/interp_convert.cc#L200-L274),
[controller canonical source](https://github.com/LinuxCNC/linuxcnc/blob/2.9/src/emc/task/emccanon.cc#L1263-L1283).

### Cycle-time model

The Rust estimator takes scalar path limits from the selected machine profile.
The feed caps use the configured feed and rapid limits, XYZ velocity limits,
and durations already capped by lowering. The minimum configured XYZ
acceleration and optional `max_jerk_mm_s3` supply the scalar limits. Bundled
Lab profiles use an illustrative 10,000 mm/s³. Configure a measured or
controller-specified value for a machine-specific estimate.

Each continuous run starts and ends at rest. A backward pass budgets braking
distance and a forward pass budgets acceleration distance. Each block
uses a symmetric jerk ramp, with optional constant acceleration and cruise
phases. Tangential acceleration is zero at block boundaries. Curvature and
curvature-vector variation cap speed using normal acceleration and steady-speed
geometric jerk. Nonzero deviation permits a corner velocity estimated from a
tangent fillet that fits the deviation and the neighboring lengths. Built-in
TCP programs use exact-path G61, and their estimate uses zero deviation.
The public estimator accepts a deviation such as an intended G64 P tolerance.

The analytic checks use absolute errors of at most 1e-9 s for durations and
1e-9 mm/s for the square junction speed.

| Case | Inputs | Expected duration |
| --- | --- | --- |
| Short jerk-only straight | 0.25 mm, 100 mm/s², 1,000 mm/s³ | 0.200000 s |
| No-cruise S-curve | 6 mm, 100 mm/s², 1,000 mm/s³ | 0.600000 s |
| S-curve with cruise | 50 mm at 20 mm/s, 100 mm/s², 1,000 mm/s³ | 2.800000 s |
| Trapezoid limit | Same, with 10¹⁵ mm/s³ | 2.700000 s |
| Square with exact path | Four 10 mm sides at 10 mm/s | 4.440000 s |
| Same square with 0.1 mm deviation | 4.913465 mm/s junction cap | 4.202878 s |
| Full circle, normal-acceleration cap | 4 mm radius, 10 mm/s cap | 2.938274 s |
| Full circle, geometric-jerk cap | 4 mm radius, 8 mm/s cap | 4.141593 s |

The existing nominal gate and threshold remain the defaults. A case can
select `CycleTimeModel::JerkLimited` for the `cycle-time/jerk-limited` gate.
Reports surface `cycle_time_jerk_s` for spline or jerk-selected cases with
L4 machine timing. Lab displays the optional estimate alongside the nominal
clock. A legacy nominal report keeps its existing field set. An L3-only case
has no machine profile and a jerk gate without an estimate fails for missing
evidence.

The timing model uses a scalar path budget and checks tangential and
steady-speed geometric components separately. It does not plan a physical
blend trajectory, combine all Cartesian jerk terms during transients, or
model rotary jerk, spindle acceleration, or controller-specific look-ahead.
The spline curvature bounds are conservative, so this is a comparative
estimate rather than a prediction of measured runtime.

### End-to-end coupon

The spline-link coupon plans two orthogonal passes and an eligible fixed-axis
stay-down connection. The blocked variant falls back to an existing connector.
With LinuxCNC native splines enabled, the clear variant emits one G5 block.
The default post emits 32 chords for the same span. Both programs pass
independent readback and L5 fidelity, have zero simulated collisions, and
leave the same remaining stock volume after cutting.

The continuous symmetric replay separation is bounded by 0.004418 mm at a
0.010 mm coupon tolerance. The posted exact-path jerk estimate is 14.532154 s
for the native program and 15.851957 s for the fallback, an 8.33% reduction
for this coupon.

The finishing planner accepts `operation.overrides.spline_stay_down = true`.
LinuxCNC TCP exposes `native_splines` as a post option, and camcheck accepts
`--native-splines` for posted runs. Native output with configured carriage
limits needs a physical work offset and tool gauge length in the setup.
The standard app setup currently leaves that offset unspecified and uses
the certified chords. The coupon supplies both values explicitly.

The existing LinuxCNC XYZ facing snapshot matched byte for byte. The G-code
decoder golden reports, prismatic trace regression at both mounts, and
faced-mold finishing regression also passed. No acceptance baseline files
were regenerated.
