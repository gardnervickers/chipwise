# Chipwise contact

## Locate

For a part-frame guide point `g`, tool axis `u`, and unit projection
direction `d`, the programmed tip follows `g + t d`. Locate starts at
`t_max`, descends toward `t_min`, and returns the first contact with the
two-sided triangle mesh. Both limits are inclusive. A miss returns
`t_min` with `touched = false`. A start pose already penetrating the mesh
returns `StartInCollision`. A start pose on the boundary is a contact,
including a tool grazing a vertical wall. The model is a triangle surface
and can have open seams.

Lengths are in millimetres. The tool axis points from the programmed tip
toward the spindle. Locate accepts any unit projection direction `d`.
`d = u` uses the axial fast path at any orientation, `d = -u` pulls up into
an overhang, and `d` perpendicular to `u` pushes at fixed tool height.
`ToolPose::to_tool_frame` maps the tip to the origin and the axis to +Z. It uses the shortest rotation from part +Z as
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
| `Locator::locate_grid(&grid)` | Regular axial grid perpendicular to the tool axis. X advances fastest and Y is axis cross X. |
| `Locator::locate_directional(&query)` | Force the general solver, including for axial cross-checks. |
| `Locator::locate_push_fibres(guides, axis, direction, [t_min, t_max])` | Cast transverse fibres in both directions, preserving guide order. |
| `Locator::sample_guide(&guide, &options, &budget)` | Locate and certify intervals of a polyline guide. |
| `Locator::sample_guides(guides, &options, &budget)` | Parallel adaptive guides in input order. |
| `Locator::numerical_tolerance()` | Solver refinement bound in millimetres, capped at 1e-6 mm. |

The contact witness is on the original mesh, in the part frame. Vertex
and edge indices refer to mesh vertices. Normals follow mesh winding or
use the mesh's pseudonormals, when defined. `band_index` indexes the offset
profile's `bands()`. An implicit top cap has no band index and is
non-cutting. `SegmentRole::NonCutting` is a stop indication for a cutter
flank or an assembly component outside the cutting envelope. Check
`touched` before consuming witness or role fields.

The reduction compares the travel parameter, triangle index, feature, then band order.
Vertex precedes edge, then facet, for equal heights on one triangle.
The returned witness is deterministic at any Rayon thread count.

## Axial solver

A swept cylinder from the offset profile bounds supplies conservative
part-frame BVH candidates. The shared gatherer takes explicit
`BoundingCylinder` bands, reuses its buffers and returns transformed
triangles with original indices and winding, sorted by triangle index.
Axial grids gather an expanded set for a short block of adjacent points.
A block-local planar bound discards distant triangles before applying the
original per-query transform and narrow phase.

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

## Directional solver

The broad phase encloses the complete tool extent along `u` and its
translation along `d`. It uses the part-frame AABB of the swept bounding
cylinder for nearly coordinate-aligned approaches, and a padded capsule
for long diagonal approaches. A batch reuses expanded candidate sets
and projection ranges for close neighbours with matching orientations
and travel lengths. Push casts can reuse the same set from either end.
Candidates are ordered by a conservative front bound along the cast
direction. Projection range and facet-plane tests reject candidates
before the feature calculations.

The narrow phase enumerates boundary events of each profile band
against a triangle. A stationary check at the start distinguishes
penetration from grazing. With a clear start, the largest in-range
event determines the first contact. Concave meridians can produce
disjoint occupied intervals. The implicit top-cap interior is an exit
when descending with a positive axial component. Its rim is represented
by the adjoining side band.

| Feature | Directional calculation |
| --- | --- |
| Vertex | Ray-circle and ray-sphere quadratics, plane intersections for caps, and bracketed intersections of the actual signed radial gap for cones and outer circular arcs. |
| Facet | Solve its support plane against each band rim or a stationary meridian point, then check the witness against the triangle. |
| Edge | Intersect the cutter with the sweep plane through the mesh edge. Use whichever of axial height and transverse distance gives a well-conditioned chart. Straight meridians give a quadratic aperture and quadratic stationarity equations. Spheres use a ray-cylinder intersection about the edge. For an outer arc the filled slab and its plane section are convex. The half-aperture is concave in the chart, so the two travel extrema have monotone derivative brackets. |

For inner arcs and uncertain root brackets, axial subdivision bounds
the profile by frusta. A chord and a tangent provide inner and outer
radius envelopes, with their roles determined by the curvature of the
meridian. Intersecting the enclosing frustum gives an upper bound in
**travel distance**. An inscribed frustum or a disc sampled with
`Profile::radius_at` supplies a feasible lower witness. The result is
verified against the offset profile's signed distance. Unresolved
travel bounds or witness errors return `ContactError::Precision`.
The bounds cover refinement against the supplied mesh, with separate
floating-point roundoff and tessellation terms.

### Push-cutter fibres

`locate_push_fibres` requires `d` perpendicular to `u`. For every input
guide, `from_max` casts from `t_max` and `from_min` casts from `t_min` by
reversing the direction and the range. Both return `t` in the original
coordinate. Each result reports its own start collision. A miss returns
the opposite endpoint. With two clear endpoints, the exterior free
segments extend from each endpoint up to its first contact. Interior
free gaps may exist between the two contacts. Use shorter search
intervals to investigate gaps.

## Adaptive sampling

`Guide` accepts a `Polyline3`, either a fixed tool axis or one axis per
retained vertex, and either a fixed projection direction or projection
along the tool axis. Axis interpolation follows the shortest spherical
arc on each segment. Supply an intermediate axis to resolve consecutive
antipodes. The parameter `s` is guide arc length in millimetres. Every
polyline corner appears in the result. A one-point guide returns one
sample. Curved guides can be supplied as polylines, with separate
accounting for the curve approximation.

`AdaptiveOptions` defaults to 1 mm initial spacing, a 0.001 mm minimum
step and 24 bisections per initial interval. Consecutive samples are
paired with a status.

- `Certified` bounds deviation of the located tip from the corresponding
  point on its chord. The interval has a uniform touch state and band role.
- `Transition` brackets a contact/miss or cutting/non-cutting change
  within the minimum step. Same-phase jump brackets also use this status
  and are indexed in `AdaptivePath::jump_intervals`. The jump classifier
  uses a large height gap that persists through bisection.
- `Unresolved` means the minimum step, maximum depth or parameter
  precision was reached without a certificate or a bracket. Near-grazing
  approaches can remain unresolved. Statistics count such intervals separately.

For a fixed axial cast, translate each candidate triangle opposite the
tip chord. The swept triangle is a convex prism, and its boundary bounds
the first contact parameter over the interval. For arbitrary projections
and varying axes, the upper bound encloses the full approach by the convex
hull of the interval endpoint sweeps with a displacement margin. An
explicit separating plane against this envelope certifies clearance.
The role test also excludes opposite-role surfaces above the lower
contact bound. Midpoint samples guide subdivision and report observed
error. Swept bounds can detect a ridge between all of those samples.

The lower certificate requires full chord coverage by feasible
intersections within the locate limits. Strictly interior signed-distance
witnesses supply neighbourhoods along the guide, and an affine witness
inside one triangle can continue across the chord. Inscribed convex
band pieces and an enclosed sphere contribute further occupied intervals.
Their union can cover a chord across triangle and band boundaries,
including flank contact on a ball cutter.

For varying axes, the chord error of the rotating geometry is bounded by
`R theta² / 8`, with `R` the maximum distance from the tip and `theta`
the angle between interval endpoints. Projection along the axis adds the
chord error of the endpoint products `t d` and their mixed variation.
The lower test accounts for tool motion relative to its reference frame.
Record `stats.max_chord_deviation` and `stats.max_orientation_deviation`
with `ToleranceUse::record`. `max_observed_chord_deviation` reports the
largest checked midpoint deviation. Strategy code handles brackets and
unresolved intervals before emitting machining chords.

## Consumers

- **WP-11** uses `locate_push_fibres` for the two exterior boundaries of
  each transverse fibre and `locate` for an individual cast.
- **WP-12** uses `CandidateScratch::gather` with a stationary interval
  and an explicit selection of non-cutting bands for assembly clearance.
- **WP-14** uses `sample_guides` for fixed and rotary guide patterns and
  records the Contact and Orientation bounds. It can keep the part-frame
  tips and axes directly, then handle misses, transition brackets,
  non-cutting stops and unresolved intervals as strategy decisions.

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

The directional tests cover analytic features and tall walls, 34
review regression seeds, and 896 balanced random casts with varying
cutter geometry and approach angles. The original 288-case reference
test also checks rotation invariance to 1e-9 mm. The separate review
probe reported zero bad directional casts across 14,312 and 71,602
queries using different seed multipliers.

Mold push ends agree with independent ball and cylinder probes. Adaptive
tests cover the narrow ridge, cylinder tessellation, same-phase jumps,
cap and flank role boundaries, and smooth oblique contact with fixed and
30° varying axes. Outputs are byte-stable at 1, 2 and 8 threads.

Run the mold regressions and loose timing measurements in release mode.

```sh
nix develop -c cargo test -p chipwise-contact --release --test locate_mold -- --ignored --nocapture --test-threads=1
```

Timings use a 6 mm ball and 14 Rayon threads on an Apple M4 Max.
See the [timing fixture](tests/fixtures/locate/timing.md) for load averages,
profile measurements, query counts and the four-grid byte comparison.

| Workload | WP-10a | WP-10b |
| --- | ---: | ---: |
| Axial +Z | 153,102 points/s | 282,376 points/s |
| Axial 30° tilt | 131,687 points/s | 238,226 points/s |
| Directional 45° | | 73,993 points/s |
| Push at Z = 8.75, 17.5 and 26.25 mm | | 3,699,138 / 220,731 / 54,407 fibres/s |
| Adaptive, whole mold at 0.5 mm stepover | | 3.069 s, 54,065 samples |

## Clearance

`chipwise_contact::clearance` provides cutting gouge, component clearance,
swept certificates, and accessibility queries. Build a `ClearanceScene` from
named part, fixture, stock, and machine obstacles. Inputs and witnesses use
part-frame millimetres, with the tool axis pointing toward the spindle.

Use `ClearanceChecker` when a planner needs both gouge and collision checks.
For swept motion, `SweepStatus::Clear` certifies the full move. Pose reports
carry sampled witnesses and conservative bounds. See the clearance module
documentation for the surface rules and the kinematics and stock interfaces.
