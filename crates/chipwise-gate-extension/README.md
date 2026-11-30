# Chipwise gate extension

This test-only crate implements a cone chart, a ring pattern that selects free
passes containing stock, and a travel-lead axis policy using public APIs.
Planning uses a manually constructed `CutterShape::Generic(Profile)`. The
profile describes a ball endmill so the
fixture can assert exact assembly equivalence with the corresponding named
simulator tool.

| Test | Status | Evidence |
| --- | --- | --- |
| `cone_lift_generic_contact_and_stock_point_queries` | Pass | Cone lift, seam and chord bounds, varying axes, and real stock and retained-part point queries with the Generic cutter. |
| `ring_passes_keep_free_runs_containing_stock` | Pass | The pattern selects certified-free segments that contain material, preserves clearance at their ends, and rejects unresolved contact. |
| `authored_cone_ring_through_posted_replay` | Pass | An authored ring interval and the generic assembly exercise the full shared gate on `xyzbc-head-head` and `iso-tcp`. The canonical cut changes axis and posted replay removes material. |
| `stock_selected_cone_ring_through_posted_replay` | Ignored, H1 | Substitutes a ring pattern that needs stock and certified retained-part sections in the same chart. It uses the same shared gate as the authored case. |

From the development shell at the workspace root:

```sh
export CARGO_BUILD_JOBS=8
cargo test -p chipwise-gate-extension --release -- --test-threads=8
cargo test -p chipwise-gate-extension --release -- --ignored --test-threads=8
python3 scripts/check_gate_extension.py origin/main..HEAD
```

The `--ignored` command currently fails at the pattern stage with the `H1`
diagnostic. It exercises the integration through `GateRun::verify`. Replace the
`ring_sections` stub when the public chart APIs land, then remove the `ignore`
attribute once the same test passes.

## Upstream APIs needed

- [`camcore/src/chart.rs`](../chipwise-camcore/src/chart.rs) exposes a public
  planning `Chart` with offset lifts, pullback metric and certified lifted
  chords. It can accept the external `ConeChart` today. The same mapping,
  depth and seam convention need to be consumable by contact and stock queries
  through a chart contract in a crate all three consumers can depend on.
- [`contact/src/level.rs`](../chipwise-contact/src/level.rs) requires a
  separate `LevelChart` that supplies `pose`, `blocked` and certified `fibres`.
  [`LevelContact::blocked_at`](../chipwise-contact/src/level/fibres.rs)
  supports arbitrary poses, while `blocked_fibres` only handles straight
  translations perpendicular to a fixed tool axis. The missing interface must
  return blocked and unresolved intervals along a custom chart fibre whose
  tip follows the chart lift and whose axis follows the operation's policy.
  Current reusable level adapters are `PlanarLevel` and `CylinderLevel`.
- [`stockview/src/lib.rs`](../chipwise-stockview/src/lib.rs) exposes
  `StockView::section` and `section_raster` for `PlaneFrame`, and
  `cylinder_section` and `cylinder_section_raster` for its concrete
  `CylinderChart`. The missing query must return material intervals or an
  equivalent section on a supplied custom chart level with its seam and
  coordinate convention. `StockView::occupied` classifies individual points.
- [`sim/src/tool.rs`](../chipwise-sim/src/tool.rs) and
  [`camcheck/src/case.rs`](../chipwise-camcheck/src/case.rs) need a replay-tool
  constructor accepting arbitrary `chipwise_cutter::Profile` geometry. The
  present test uses a geometrically equivalent ball descriptor for replay.
- [`camcore/src/link/check.rs`](../chipwise-camcore/src/link/check.rs) limits
  cut-covered axial withdrawal to four named cutter shapes. A geometry-based
  certificate could also allow eligible `Generic` profiles to withdraw from
  the cut. This fixture places both ring ends outside raw stock.

## Core edit check

CI can pass `base..head` to `scripts/check_gate_extension.py` with both refs
present locally. The script reports each protected core path changed by a
commit that also changes this extension crate. It compares merge commits to
their first parent. Run it as a separate CI check because the source suite
can run without a Git comparison range.
