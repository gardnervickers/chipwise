# Chipwise contact

## Axial locate

For a part-frame guide point `g`, tool axis `u`, and unit projection
direction `d`, the programmed tip follows `g + t d`. Locate starts at
`t_max`, descends toward `t_min`, and returns the first contact with the
two-sided triangle mesh. Both limits are inclusive. A miss returns
`t_min` with `touched = false`. A start pose already penetrating the mesh
returns `StartInCollision`. A start pose on the boundary is a contact,
including a tool grazing a vertical wall. The model is a triangle surface
and can have open seams.

Lengths are in millimetres. The tool axis points from the programmed tip
toward the spindle. Axial locate uses `d = u` at any orientation, including
-Z. Directions differing beyond normalization roundoff return
`ContactError::Unsupported`. `ToolPose::to_tool_frame` maps the tip to the
origin and the axis to +Z. It uses the shortest rotation from part +Z as
its roll convention, with a half turn about part +X at -Z. The cutter's
surface of revolution makes the choice of tool X immaterial to contact
height.

The locator applies `Profile::offset(allowance)` once. It keeps the offset
profile in the programmed frame. For a cutter whose lowest point is at
Z = 0, the lowest point after offset is at Z = −allowance. This makes the
programmed tip stop exactly allowance above a flat floor perpendicular to
the axis. For a ball nose touching a plane with unit normal `n` toward the
tool, its center is `g + (t + R) u`. Offsetting increases the center's
required distance to the plane from `R` to `R + allowance`, so the increase
in `t` is `allowance / dot(n, u)` while the witness stays on the nose.

## API

The locate result is `chipwise_contact::locate::Contact` (re-exported at the crate root as `LocateContact`); the root `Contact` is the clearance witness.

| Entry point | Contract |
| --- | --- |
| `Locator::new(&bvh, &cutter, allowance, &budget)` | Prepare a cutter and borrow the part BVH. |
| `Locator::from_profile(&bvh, &profile, allowance, &budget)` | Prepare a user-supplied profile or an assembly profile with the same controlled-point convention. |
| `LocateQuery::axial(guide, axis, t_min, t_max)` | Construct a query with a validated `Unit3`. `LocateQuery::new` accepts raw vectors and checks lengths and finiteness. |
| `Locator::locate(&query)` | Return the tip, parameter, source triangle, feature, mesh witness, normal and profile band role. |
| `Locator::locate_batch(&queries)` | Parallel input-order results in the active Rayon pool, with per-task candidate scratch reuse. |
| `Locator::locate_grid(&grid)` | Regular grid perpendicular to the tool axis. X advances fastest and Y is axis cross X. |
| `Locator::numerical_tolerance()` | Axial bound for numeric refinement, in millimetres. |

The contact witness is on the original mesh, in the part frame. Vertex
and edge indices refer to mesh vertices. Normals follow mesh winding or
use the mesh's pseudonormals, when defined. `band_index` indexes the offset
profile's `bands()`. An implicit top cap has no band index and is
non-cutting. `SegmentRole::NonCutting` is a stop indication for a cutter
flank or an assembly component outside the cutting envelope. Check
`touched` before consuming witness or role fields.

The reduction compares height, triangle index, feature, then band order.
Vertex precedes edge, then facet, for equal heights on one triangle.
The returned witness is deterministic at any Rayon thread count.

## Axial solver

A swept cylinder from the offset profile bounds supplies conservative
part-frame BVH candidates. The shared gatherer takes explicit
`BoundingCylinder` bands, reuses its buffers and returns transformed
triangles with original indices and winding, sorted by triangle index.

Every current `Profile` consists of lines and circular arcs, including
`CutterShape::Generic`. The solver dispatches by elementary band, splitting
circular bands at radial extrema into monotone axial slabs. Projecting
a filled slab along the tool axis gives a disc. The first intersection
parameter for a mesh point `p` in that disc is `p.z - h(r)`, where `h`
is the lowest occupied tool height at radius `r` within the slab. The
maximum of these parameters over a triangle gives entry. Reflecting Z
and using the upper slab envelope gives exit when the entry is above
`t_max`. The swept intersection parameters for one triangle and one
slab form a closed interval because the projected triangle clipped to
its radius is connected and each included point has a continuous axial
interval. This lets the bounded query skip geometry entirely above the
starting tool and distinguish a start collision from radial grazing.

| Band | Vertex, edge and facet tests |
| --- | --- |
| Disc or annulus | Constant vertex height within the radial bounds. On an edge, clip against the rim circles. On a facet, maximize mesh Z along the projected plane gradient at a rim or use a witness on a horizontal plane. |
| Cylinder | The lower rim and the filled section at its lower end give the first axial intersection. For a vertical facet, both height extrema at a given XY lie on edges. |
| Cone | Linear vertex height in radius. The edge stationary equation solves `dz_edge/dx = (dz_tool/dr) x / hypot(x, offset)`, where `x` is distance along the projected edge from its closest point to the axis. A stationary ray in a facet has constant contact height and reaches a rim or edge. |
| Sphere | Vertex height by a circle square root. An edge's vertical plane cuts the sphere in a circle, giving an analytic stationary height. A facet tangent follows from its unit normal and is checked against the triangle and band limits. |
| Torus | Vertex and facet queries use the same circular meridian shifted by its signed radial center. With monotone edge radius, the convex branch uses a bracketed stationary solve. An inner branch uses interval subdivision with a radial secant bound. |

The tested feature set includes all triangle vertices, clipped edge
endpoints, edge stationary points, facet interior tangent points, and
the maxima at clipped band rims. Degenerate triangles still participate
through their vertices and edges. For a descent from above an undercut
head, the lower surface supplies the first axial contact. Accessing the
underside of the part with the upper side of an undercut head requires
a suitable directional approach.

On an edge interval with monotone radius, the largest mesh Z minus the
smallest tool height is an upper bound on the contact parameter. For the
concave radial height of an inner circle branch, the secant lies below
the tool height. Its cone maximum provides a tighter upper bound.
Refinement retains a sampled witness as the lower bound. The edge
solvers aim for 1e-10 mm where representable and certify within the
smaller of 1e-6 mm and the budget's contact share.

If the band solver cannot certify the bound, the profile-driven fallback
subdivides axial slices and evaluates their radii with `Profile::radius_at`.
Over a monotone slice interval `[a, b]`, the largest mesh Z under the disc
at `b` minus `a` bounds the maximum from above. A sampled slice supplies
the lower bound. The fallback uses the same numerical tolerance and is
cross-checked against the elementary solver in tests. Unresolvable
bounds return `ContactError::Precision`. These are bounds on refinement
against the supplied mesh in exact arithmetic, with floating-point
roundoff and the mesh's separate tessellation error outside the bound.

## Consumers and next increment

- **WP-11** can use the axial locator to verify representative heights and
  `ToolPose` for coordinate transforms. Horizontal level loops need the
  push contact intervals in the level module.
- **WP-12** can use `CandidateScratch::gather` with a stationary interval
  and an explicit selection of non-cutting bands for assembly clearance
  against the part, fixtures and stock.
- **WP-14** can batch fixed-axis or rotary guide points with
  `LocateQuery::axial`, keep returned part-frame tips, and handle misses
  and non-cutting roles as strategy decisions.

For **WP-10b**, keep the general query shape. Directional locate needs a
conservative sweep bound covering both translation along `d` and the
cutter's extent along `u`. Its narrow phase needs entry and exit intervals
in `t` for each solid band and mesh triangle. In a transverse projection
the radial coordinate changes during travel, so using just the axial
height graph would lose undercut events. Preserve clear-start, grazing
and segment-boundary semantics.

Adaptive guide sampling needs a bound on deviation of the contact path
from its tip chord and needs to account for contact/miss and role
transitions. Midpoint distances can guide subdivision, but a midpoint
alone can miss a narrow ridge. Use conservative candidate bounds across
the guide interval to certify skipped regions. If the axis changes,
include the linear effect of orientation within the orientation share
of the tolerance budget. Reusing preceding candidates or ordered query
batches can improve throughput without changing the geometric bounds.

## Verification

`locate_analytic` covers 12 cutter forms, feature and band boundaries,
allowance and non-cutting roles. Off-axis edges cover gentle and steep
slopes, rim contacts, both tapered-ball bands, and a finite segment
whose unconstrained maximum falls beyond its endpoint.

`locate_reference` covers 384 seeded queries over full-sphere orientations
and checks rotation invariance to 1e-9 mm. Its independent barycentric
sampler bounds reference height error by 0.001 mm. It also runs the full mold grid at 20°, 45° and −Z,
and independently checks 24 probes per orientation by bisecting
ball-to-triangle distance. The maximum differences were 4.386e-8,
4.703e-8 and 2.384e-7 mm, respectively, with matching classification.

The Z-up [camlib mold reference](tests/fixtures/locate/README.md) agrees
on all 2,806 queries, with 2,584 contacts, 222 misses and maximum height
difference 2.131628207280e-14 mm. The same grid produces identical
serialized results with single-query, grid and batch APIs at 1, 2 and
8 Rayon threads.

Run the loose timing measurement in release mode.

```sh
nix develop -c cargo test -p chipwise-contact --release --test locate_mold locate_mold_timing -- --ignored --nocapture
```

Measured on an Apple M4 Max with 14 Rayon threads. Each row uses a
200,000-point grid at 0.24 mm spacing, with BVH construction excluded.

| Tool axis | Time | Points/s | Start load average (1/5/15 min) |
| --- | ---: | ---: | --- |
| +Z | 1.431 s | 139,811 | 23.70 / 16.13 / 30.95 |
| 30° about X | 1.913 s | 104,522 | 23.70 / 16.13 / 30.95 |

## Clearance

`chipwise_contact::clearance` provides cutting gouge, component clearance,
swept certificates, and accessibility queries. Build a `ClearanceScene` from
named part, fixture, stock, and machine obstacles. Inputs and witnesses use
part-frame millimetres, with the tool axis pointing toward the spindle.

Use `ClearanceChecker` when a planner needs both gouge and collision checks.
For swept motion, `SweepStatus::Clear` certifies the full move. Pose reports
carry sampled witnesses and conservative bounds. See the clearance module
documentation for the surface rules and the kinematics and stock interfaces.
