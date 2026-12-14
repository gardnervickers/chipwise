# Chipwise cutter geometry

The tool frame uses millimetres. Its programmed tip is at `z = 0`, `+z`
points toward the spindle, and `r` is the non-negative distance from the
axis. In the part frame the tool axis is a unit vector from tip to spindle.
Shape angles are radians. Catalog mapping converts catalog degrees, including
included drill and chamfer angles and taper half-angles.

Tapered flat and ball end mills require `geometry.tip_diameter`, the flat tip
or ball nose diameter, plus `geometry.taper_angle` and `geometry.flute_length`.
If supplied, `geometry.diameter` must agree with the modeled diameter at the
flute end within 0.01 mm. See the [tool schema](../../cam/tools/SCHEMA.md#tapered-end-mills)
for the formulas.

## Types

| Type | Contract |
| --- | --- |
| `CutterShape`, `BarrelForm`, `Cutter` | The shape records named geometry. The validated cutter profile is authoritative and carries cutting roles. |
| `Profile`, `ProfileSegment`, `ProfilePoint`, `SegmentRole` | An axially ordered line and circular-arc meridian. Each axial section is a filled radial disc. A standalone off-axis top has an implicit cap for solid queries. |
| `Band`, `BandSurface`, `BoundingCylinder` | Ordered exact contact primitives and conservative per-segment axial bounds. |
| `Assembly`, `AssemblyGeometry`, `AxialCylinder`, `Component`, `ComponentKind` | The exposed cutter, neck, shank, holder and spindle nose in the same tool frame. |
| `CutterError`, `AssemblyIssue`, `MappedCutter`, `MappedAssembly`, `MappingNote` | Geometry errors, assembly findings and assumptions made during catalog conversion. |

## Consumer entry points

- WP-10/11 contact uses `Cutter::profile().bands()` for elementary surfaces
  and `bounding_cylinders()` to prune candidates. Filter on
  `SegmentRole::Cutting` for surface contact. Use `Profile::signed_distance`
  and `contains` for solid tests. The signed distance is to the entire
  profile boundary, including any implicit cap and non-cutting surfaces.
- WP-12 clearance uses `Assembly::non_cutting_bands()`, the merged
  `Assembly::profile()`, and its bounding cylinders. `Assembly::check()`
  reports clipped lengths and incompatible dimensions. `reach()` uses the
  largest cutting radius. `reach_for_opening(diameter)` accepts an explicit
  centered opening.
- WP-13 stock view uses `radius_at`, `radius_interval_at`,
  `bounding_cylinder`, `inverted`, and `offset`. Reflect about the tip
  plane for inverse-tool sweeps. A Minkowski allowance includes both end
  faces and remains in the original frame. Use `translated` to move its
  new lowest point to zero. `to_polyline_with_budget` uses the tessellation
  share and returns its recorded chordal deviation.
- The simulator can use the same profile queries for sweeps and use
  `Assembly::components()` for collision attribution. Keep the simulator's
  tool identity and legacy input adapter at its boundary. Tapered holder
  surfaces and bullnose arcs are available directly as analytic bands.
  Threaded tools map to outer envelopes, so preserve operation-specific
  tap material-removal semantics during a migration.

These public types form the WP-03 wave-zero contract. Build from native
catalog definitions with `Cutter::from_tool` or
`Assembly::from_library_tool` and inspect the returned mapping notes before
using estimated geometry for clearance.
