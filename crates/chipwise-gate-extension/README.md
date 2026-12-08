# Chipwise gate extension

This test-only crate implements a cone chart, a ring pattern that selects free
passes containing stock, a travel-lead axis policy and a voxel stock model
using public APIs.
Planning uses a manually constructed `CutterShape::Generic(Profile)`. The
profile describes a ball endmill so the
fixture can assert exact assembly equivalence with the corresponding named
simulator tool.

| Test | Status | Evidence |
| --- | --- | --- |
| `cone_lift_generic_contact_and_stock_point_queries` | Pass | Cone lift, seam and chord bounds, varying axes, and real stock and retained-part point queries with the Generic cutter. |
| `ring_passes_keep_free_runs_containing_stock` | Pass | The pattern selects certified-free segments that contain material, preserves clearance at their ends, and rejects unresolved contact. |
| `authored_cone_ring_through_posted_replay` | Pass | An authored ring interval and the generic assembly exercise the full shared gate on `xyzbc-head-head` and `iso-tcp`. The canonical cut changes axis and posted replay removes material. |
| `stock_selected_cone_ring_through_posted_replay` | Pass | The pattern receives the gate's incoming snapshot through `PatternCtx::stock`, takes material intervals with `StockView::material_intervals_on` and a certified retained-part fibre with `LevelContact::chart_fibre` along the cone ring, using the policy's lead axis as an `AxisField`. |
| `stock_selected_cone_ring_plans_against_an_outside_stock_model` | Pass | The same ring planned and linked against `VoxelStock`, a stock model in this crate's tests written against `chipwise_stockview::StockModel` only, through `GateRun::verify_with_stock`. The canonical path and the posted program equal those planned on the built-in stock. |
| `voxel::an_application_can_keep_a_voxel_stock_for_a_job` | Pass | `VoxelStock` as a `chipwise_stockview::StockSnapshot` with the four required methods: a commit returns the next snapshot and leaves the first unchanged, and a rapid into stock comes back as a contact on its own toolpath item, placed by `Lowered::contacts`. `chipwise-cam`'s `outside_stock` test plans a job on it through a `StockBuilder`. |
| `voxel::a_voxel_stock_conforms_as_a_snapshot` | Pass | `chipwise_stockview::conformance::check_snapshot` on `VoxelStock`. Two more `conformance_catches_*` tests hide a commit's contacts and give every snapshot one fingerprint, and expect exactly that report. |
| `voxel::a_voxel_stock_written_outside_the_core_conforms` | Pass | `chipwise_stockview::conformance::check` on `VoxelStock` at two pitches: certificates, commits, immutability and determinism, with over 90% of known-clear regions proved clear. Three `conformance_catches_*` tests give the model a defect and expect the suite to report it. |

Run from the development shell at the workspace root.

```sh
export CARGO_BUILD_JOBS=8
cargo test -p chipwise-gate-extension --release -- --test-threads=8
python3 scripts/check_gate_extension.py origin/main..HEAD
```

`ConeChart` implements `chipwise_geom::ChartGeometry`, including a certified
`lift_speed_bound`, and adds only `lift_polyline` for camcore's `Chart`. No
core crate knows about the cone.

## Upstream APIs needed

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
