# Chipwise CAM generality gate

The gate uses one runner for all slices. It runs `camcore::pipeline::plan`
with `StandardLinker`, validates the canonical path, lowers it using the
profile's kinematics and the linker's `PoseClearance`, and emits NC through
the TCP dialect registry. Camcheck decodes the emitted text and runs the
stock and fixture oracles on those decoded moves.

`Slice::preparation` accepts prior canonical operations in the same part
frame. The planner and lowerer query a dexel snapshot made by committing
these paths. Camcheck separately replays the preparation and transfers its
final stock into the posted finish replay. The cycle time and stock-removal
gate measure the finish from that point.

`GateRun::run` runs the chain once and reports completed stages, the first
failure, available path artifacts, arc counts, and gate verdicts.
`GateRun::run_twice` also repeats a passing run and requires the same posted
bytes; one test for each strategy runs its slice that way. `GateRun::verify`
and `GateRun::verify_twice` return an error if the report has a failure.
`GateRun::run_dialects` plans and links once and posts and replays that path
with each named dialect, because the plan does not depend on the dialect.
The gates require a valid path, stock removal, no gouge deeper than the case
tolerance, zero collisions or rapids through stock, and leftover on the named
target faces within tolerance plus two stock grid spacings. Rotary fixtures may specify
initial joints in `Slice::setup`. An omitted initial state makes the first
lowered pose a setup precondition.

Run in the workspace development shell.

```sh
export CARGO_BUILD_JOBS=8
cargo test -p chipwise-gate -p chipwise-gate-extension --release -- --test-threads=8
cargo test -p chipwise-gate -p chipwise-gate-extension --release --no-fail-fast -- --ignored --test-threads=8
```

The second command runs the remaining blocked cases and should exit with
the H2 contour diagnostic. The separate G1 extension crate lists its cases
in its [status table](../chipwise-gate-extension/README.md).

## The chain

The gate runs the same plan, link, lower and post chain as the app, from
[`chipwise-chain`](../chipwise-chain/README.md). `decode_posted` stays here
because it uses camcheck's independent decoder.

`xyza-table` declares no TCP, like a LinuxCNC trivkins fourth axis, so a
TCP post named for it posts with that controller's pivot post instead
(`tcp::pivot_for`). `xyza-table-tcp` is the same table with TCP.

## Status

| Slice | Machine and post | Evidence |
| --- | --- | --- |
| Plane lines, Z-up and tilted fixed axis | `xyz`, `iso-tcp` | Pass. The same ball-cutter raster uses a tilted part mounting for the second run. |
| Indexed plane lines at two A angles | `xyza-table`, `linuxcnc-tcp` | Pass. Repeats the raster in reverse at the second index in one shared-stock operation. Checks the reposition, both physical A angles, and rotary words in the NC. |
| Cylinder seam trace | `xyza-table`, `iso-tcp` | Pass. Tracks the existing helical groove across two seam crossings, including air overrun at both ends of the bar, and checks the unwrapped winding. |
| Projected-normal lobe rings | `xyza-table`, `iso-tcp` | Pass. Rings on the eccentric S3 coupon request an analytic surface normal with axial lead. The machine projection removes the axial component. |
| Simultaneous sphere contours | `xyzac-table-table`, `xyzbc-head-table`, `xyzbc-head-head`, using both TCP posts | Pass. Exercises changing axes and a mid-cut neutral-axis pole on the existing sphere cap. |
| Turbine blade wrap and split guides | `xyzac-table-table`, `xyzbc-head-table` | The mesh-normal wrap reproduces a LeadLean contact-iteration failure near the tip. The split probe uses an analytic normal and one spanwise track per broad face. It still evaluates the full blank against the blade gates. |
| Authored ruled-wall flank cut | `xyzbc-head-head`, `linuxcnc-tcp` | Pass. Authored poses preserve the ruling axis and tip endpoints through the framework. |
| Tilted 2D polyline contour | `xyza-table`, `iso-tcp` | Pass. The canonical, lowered, and posted paths have zero arcs. |
| Tilted 2D contour with arcs and a tab | `xyza-table`, `iso-tcp` | Ignored, H2. The pattern cannot carry analytic cut arcs and tab depth through linking. |
| Two-level clearing using committed stock | `xyz`, `iso-tcp` for level one | Pass, H4 resolved. Level one passes posted replay and commits removal. Level two queries the committed snapshot in its pattern, plans and links through the public chain, and commits further removal verified by occupancy. |

Run the split blade diagnostic with the full stock replay and both TCP
dialects in the development shell.

```sh
cargo test --profile ci -p chipwise-gate --test plan blade_split_runs -- --ignored --nocapture
```

## Upstream APIs needed

- H2 requires a pass representation that carries analytic chart curves and a
  local depth profile for the tab. `Pass::Chart` takes a `Polyline2` and one
  `PassInfo::depth`. `ResolvedPass` carries pose samples, and
  `StandardLinker` turns fixed-axis cutting samples into `Curve3::Line`.
  The ignored test asserts cut arcs and tab lift in the canonical path,
  circular motion in lowering and G2/G3 in NC, and retained stock at the
  tab after replay.
- The public entry point for authored poses is `Pass::Poses`. It bypasses
  contact and axis-policy evaluation once returned by a `Pattern`. A
  standalone pose-source entry point would also remove the required
  chart and pattern carrier.

## Axis-policy context

WP-14b provides `AxisCtx::env` with the part BVH, clearance scene, and
admissible axes. Policies can opt into re-location with
`AxisPolicy::needs_contact` or `needs_contact_normal`. `PassPoint` carries the
located tip and the solved normal when the locator supplies them.
`previous_axis` is available after a preceding pose has been accepted within
the piece. The projected-normal lobe retains its analytic reference so it
continues to exercise machine projection of a known direction.
