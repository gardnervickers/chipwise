# Chipwise geometry

## Charts

`ChartGeometry` maps two-dimensional coordinates and a signed depth to a
part-frame point, a unit normal toward the tool and a local metric. Positive
depth moves toward the tool. Periodic inverse coordinates use `[0, period)`
on each periodic axis. The lift accepts unwrapped coordinates, and
`unwrap_near` selects the branch nearest a reference.

Custom charts can supply certified speed or chord deviation bounds.
A uniform metric gives a speed bound over a whole straight chart segment.
For a varying metric, a bound must account for the entire segment. Returning
`None` signals that a certificate is unavailable. `StandardChart` describes
planes and cylinders whose coordinates exactly match the shared conventions
so consumers can use their specialized algorithms.

## 2D geometry for profiling and clearing

| Geometry | camlib and the old engine | Existing `plane2d` | Gap |
| --- | --- | --- | --- |
| Profile offsets | `profiles.rs::offset_profiles` offsets regions and rejects lost or split boundary ownership | `Region2::offset` and `cutter_region` construct filled offsets with error accounting | Per-boundary inside, outside and on requests, repeated rings, and explicit source loss |
| Part unions and keep-outs | `planar.rs::boolean_prepared` and `planar/difference.rs` | `Region2::boolean`, including analytic simple Booleans and sparse curved difference | Keep arcs when independent part regions can be combined without clipping |
| Level sections | Old engine `plan.rs::slice_with_gap` and `boundary`, plus camlib `planar.rs::group_loops` | `Bvh::section_plane`, `Region2::from_contours`, `fit_arcs` and chart frames | Project arbitrary sections, discard sub-resolution loops and fit while preserving nesting |
| Open edges | `pocket.rs` generates off-stock entry candidates | `Region2::signed_clearance` and analytic `Seg2` | Split and label boundary stretches, and measure stock-band width |
| Tabs | `contour/tabs.rs` and `profiles.rs::{tabbed_loop, sub_curve}` | `Contour2` arc-length queries and analytic `Seg2` evaluation | Constrained placement, depth profiles and arc-preserving splits |
| Leads | `contour/entry.rs` and `profiles.rs::lead_point` | `Seg2` tangents and `Region2` clearance | Side-aware lead geometry, continuous region checks and ordered fallback |

All distances are in chart millimetres. A closed `Region2` has CCW outer
rings and CW holes. Ring indices refer to the canonical order of the specific
region passed to each operation, so resolve them again after a Boolean or a
new section.

### WP-21 profiling

1. Build a right-handed `Rigid<Chart, Part>` with the level's origin on the
   section plane and chart +Z along its normal. Call `section_region` on the
   BVH, or `region_from_section` for existing section loops. Set the weld
   tolerance for the mesh seams and the fit tolerance for two-way deviation
   from the projected traces. A fit that would change nesting falls back to
   the projected lines. Set `min_feature_mm` to drop components and empty
   holes with effective width `2 * area / perimeter` below that resolution,
   or zero to retain them. Track mesh chord error and welding separately.
2. Combine part regions with `Region2::boolean` and `BooleanOp::Union`.
   Axis-separated operands keep their original geometry even when they have
   several components. Use `BooleanOp::Difference` to subtract keep-outs in
   the same chart. The analytic paths retain arcs where supported. Use the
   returned `Approximation` to account for any tessellation, quantization and
   normalization when the kernel uses its polygonal path.
3. For each canonical outer or hole, call `Region2::offset_profiles` with the
   desired side and tool-centre distance. Inside and outside refer to the
   area enclosed by that loop. For example, an outer wall cuts on its outside
   and a hole wall on its inside. Supply radius and stock allowance in the
   distance, plus any required error margin. `On` takes zero distance.
   Use `OffsetOptions::tolerance_mm` within the existing construction range
   of 0.0000001 to 0.01 mm. Repeat a distance to get matching spring-pass
   geometry. Inspect `ProfileTopology` and `lost_source_mm` before scheduling
   the ring. Local losses include ordinary corner trims and can identify a
   closed-off slot even if one ring survives. Each request offsets one loop
   independently. For nearby walls or islands, build the coordinated allowed
   tool-centre region using the filled offsets and keep-out Booleans.
4. Use `plan_tabs` on the directed tool-centre path. The plateau is widened by
   the cutter diameter in path arc length. Corner and seam clearances cover
   the complete tab, including its longest ramps. For points specified on
   the part boundary, use `tab_positions_on_path` first. Take the path from
   `TabPlan::contour` because explicit tab positions can move the seam.
   At the current chart depth, split that path with
   `Contour2::split_at` and `TabDepthProfile::breakpoints_mm`. The depth knots
   encode vertical jumps for rectangular tabs and linear rises and falls for
   trapezoids. Splits preserve chart arcs.
5. Choose a directed join and use `LeadBoundarySide::facing` to obtain the
   cuttable side for `lead_at`. For a clockwise spindle viewed from chart
   +Z, climb travel is CW on the outside and CCW in a hole. Conventional
   travel reverses those directions. Pass the tool-centre regions as
   `LeadConstraint` values. The lead check uses the caller's tolerance over
   the whole candidate. With an arc request it tries the requested arc,
   a shorter sweep at the same radius, then the requested line. An angled
   line joins at that angle. Use angle zero for a tangent line.

WP-21 still needs H2 in camcore to carry analytic chart curves and changing
depth through the pass pipeline. A ramp on a chart arc needs both its
circular XY geometry and its depth law. Camcore and the strategy own pass
scheduling, linking, and wear compensation.

### WP-22 clearing

Use `classify_open_edges` with the level's clearing boundary and stock
region. It partitions each original segment at the stock signed-clearance
threshold. An open span is on or outside stock within the caller's tolerance.
Use `ClassifiedEdge2::subsegment` to extract its line or arc. For a cutter disk
that must be completely in air at entry, check against stock expanded by the
cutter radius and account for the stock and construction approximations.

For a matched physical stock wall span use `stock_band_width` with the
retained part **including allowance** and before the cutter-radius offset.
The result bounds the maximum shortest wall-to-part distance along that
span. This recovers the strip width for parallel or concentric walls. Given
the wall corresponding to an opening, compare the upper bound and input
uncertainty with the engagement cap before choosing straight or contour
paths from air. Entry selection and the no-orbit policy belong to clearing.
