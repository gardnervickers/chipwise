# Chipwise cutter geometry

The tool frame uses millimetres. Its programmed tip is at `z = 0`, `+z`
points toward the spindle, and `r` is the non-negative distance from the
axis. In the part frame the tool axis is a unit vector from tip to spindle.
Shape angles are radians. Catalog mapping converts catalog degrees, including
included drill and chamfer angles and taper half-angles.

For tapered flat and ball end mills, catalog mapping treats `geometry.diameter`
as the largest cutting diameter, measured at the flute end. A mapping note
records that assumption and the derived tip or ball nose diameter.

## Circle-segment catalog tools

Set the native catalog `kind` to `barrel_endmill` or the flat CAM tool
`type` to `barrel_mill`. In a native row, put `barrel` in `geometry`. In a
flat CAM row, put `barrel` alongside `flute_length`. In both formats the
`barrel` object gives `form`, `profile_radius`, and `contact_zone_length`.
The form-specific inputs are as follows.

| `form` | Dimensions |
| --- | --- |
| `tangent` | `barrel.crown_height` is the axial distance to the widest point. Supply the maximum `diameter` or the flat-face `tip_diameter`. |
| `taper` | Supply `tip_diameter` and the virtual cone `taper_angle` in degrees to the tool axis. The maximum diameter is derived at the end of the flutes. |
| `lens` | Supply the cylindrical flank `diameter`. The spherical tip has zero tip diameter. |

The optional `corner_radius` is the blend from the main circle to the bottom
face for tangent and taper tools or to the side for a lens. It defaults to
zero. Redundant diameters must agree with the profile. `flute_length`,
`neck_diameter`, `neck_length`, `shank_diameter`, and holder dimensions use the
usual tool-frame conventions.

`contact_zone_length` is the meridian arc length centered on the main cutting
circle segment, measured along the circle in millimetres. It must fit inside
the segment with the specified `profile_radius`. This range governs requested
contact points. The entire flute envelope participates in contact and stock
removal. `Cutter::barrel_contact_zone` exposes the authoritative arc and its
usable length.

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
