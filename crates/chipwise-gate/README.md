# Chipwise CAM generality gate

The gate uses one runner for all slices. It runs `camcore::pipeline::plan`
with `StandardLinker`, validates the canonical path, lowers it using the
profile's kinematics and the linker's `PoseClearance`, and emits NC through
the TCP dialect registry. Camcheck decodes the emitted text and runs the
stock and fixture oracles on those decoded moves.

`GateRun::run` reports completed stages, the first failure, available path
artifacts, arc counts, and gate verdicts, and repeats passing runs to compare
posted bytes. `GateRun::verify` returns an error if the report has a failure.
The gates require a valid path, stock removal, no gouge deeper than the case
tolerance, zero collisions or rapids through stock, and leftover on the named
target faces within tolerance plus two stock grid spacings. Rotary fixtures may specify
initial joints in `Slice::setup`. An omitted initial state makes the first
lowered pose a setup precondition.

Run in the workspace development shell.

```sh
export CARGO_BUILD_JOBS=8
cargo test -p chipwise-gate --release -- --test-threads=8
cargo test -p chipwise-gate --release --test strategy -- --ignored --test-threads=8
```

The second command runs the strategy cases that are still blocked. They are
expected to fail at their documented framework boundaries. The separate
[G1 extension crate](../chipwise-gate-extension/README.md) exercises public
extension points and documents the chart unification boundary.

## Status

| Slice | Machine and post | Evidence |
| --- | --- | --- |
| Plane lines, Z-up and tilted fixed axis | `xyz`, `iso-tcp` | Pass. The same ball-cutter raster uses a tilted part mounting for the second run. |
| Indexed plane lines at two A angles | `xyza-table`, `linuxcnc-tcp` | Pass. Repeats the raster in reverse at the second index in one shared-stock operation. Checks the reposition, both physical A angles, and rotary words in the NC. |
| Cylinder seam trace | `xyza-table`, `iso-tcp` | Pass. Tracks the existing helical groove across two seam crossings, including air overrun at both ends of the bar, and checks the unwrapped winding. |
| Projected-normal lobe rings | `xyza-table`, `iso-tcp` | Pass. Rings on the eccentric S3 coupon request an analytic surface normal with axial lead. The machine projection removes the axial component. |
| Simultaneous sphere contours | `xyzac-table-table`, `xyzbc-head-table`, `xyzbc-head-head`, using both TCP posts | Pass. Exercises changing axes and a mid-cut neutral-axis pole on the existing sphere cap. |
| Authored ruled-wall flank cut | `xyzbc-head-head`, `linuxcnc-tcp` | Pass. Authored poses preserve the ruling axis and tip endpoints through the framework. |
| Tilted 2D contour with arcs and a tab | `xyza-table`, `iso-tcp` | Ignored, H2. The polyline version passes, with zero canonical, lowered, and posted arcs. |
| Two-level clearing using committed stock | `xyz`, `iso-tcp` | Ignored, H4. Level one passes posted replay and commits removal verified by occupancy. |

## Upstream APIs needed

- H2 requires a pass representation that carries analytic chart curves and a
  local depth profile for the tab. `Pass::Chart` takes a `Polyline2` and one
  `PassInfo::depth`. `ResolvedPass` carries pose samples, and
  `StandardLinker` turns fixed-axis cutting samples into `Curve3::Line`.
  The ignored test asserts cut arcs and tab lift in the canonical path,
  circular motion in lowering and G2/G3 in NC, and retained stock at the
  tab after replay.
- H4 requires a read-only `StockView` for the committed snapshot in the next
  pattern invocation. `PatternCtx::stock` and `PlanEnv::stock` carry
  `StockSource`, which exposes only `clearance_vertices`.
  `StockViewAdapter` publishes the hull from a snapshot and has no public
  stock query or accessor. The H4 test supplies the actual level-one
  snapshot through that adapter before resolving level two.
- A policy that depends on solved surface normals still needs the WP-14b
  context. `pipeline/orientation.rs` currently constructs
  `PassPoint::contact_normal` as `None`. The coupon policies can already
  request known analytic directions through `AxisPolicy` and
  `AxisFreedom::Flexible`.
- The public entry point for authored poses is `Pass::Poses`. It bypasses
  contact and axis-policy evaluation once returned by a `Pattern`. A
  standalone pose-source entry point would also remove the required
  chart and pattern carrier.
