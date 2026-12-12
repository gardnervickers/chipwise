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
Heights equal within roundoff are one height: the triangle's coordinates
for its own features, and the query's part-frame coordinates across
triangles. The contact keeps the higher height, witnessed by the first
triangle and feature among them, so a shared edge, or two surfaces the
tool meets together, reports the same source in any frame. A surface
closer by more than that roundoff is the contact.
The returned witness is deterministic at any Rayon thread count.

## Batch execution

`Locator::with_backend` and `ClearanceScene::with_backend` select
`ContactBackend::Scalar` or `ContactBackend::Simd`. `Planner::with_contact_backend`
passes the same choice through app planning. The default uses pulp runtime
dispatch on x86-64 and AArch64. Pulp's stable x86 dispatch uses the AVX2
x86-64-v3 feature set, including detection of FMA support. The filter
kernels use plain add, subtract, multiply, and comparisons, with no fused
operations. AArch64 uses baseline NEON. Scalar traversal handles other
targets and machines without the dispatched instruction set.

BVH leaf packets filter triangle bounds in leaf order. Oblique segment
traversal tests siblings together with conservative slabs and applies the
exact slab predicate at leaves. Candidate IDs are returned in ascending
order. Axial grids share one expanded gather per block. Upright blocks
use exact translated radial and axial bounds. Tilted blocks use inflated
projected bounds and transform surviving points with the original
subtract-then-rotate expression. The CPU solves witnesses and tie-breaks.
[`CandidateCull`](src/locate/grid_filter.rs) is the device extension point
for conservative radial packets.

Immutable meshes share BVH data across planners. Parallel construction
preserves serial node and primitive order, and winding moments are built
on demand. Adaptive guide sampling processes small packets sequentially
on its guide worker. Stock snapshot engagement also uses point probes
and distributes independent poses across workers. Chronological replay
retains ring packets.

Detailed clearance scans project triangle vertices and subdivision
midpoints in f64 packets. A line witness supplies an upper bound. The
distance to an arc's full circle, padded for roundoff and endpoint
mismatch, can reject a strictly farther arc. Surviving arc projections
keep the scalar angle test. The scan consumes samples in the same order
and uses the original edge order for ties. Support, threshold
certification and subdivision decisions remain scalar.
Both backends cache profile arc constants, reuse the root radial
projection, and shortcut norms with a zero leg.

Cold mold planning on Apple Silicon, in seconds. Each cell gives the
median and range of four rotated release trials with a fresh planner.
STEP and job preparation were outside the timer. All serialized plan
hashes matched the pre-change tree at `eeca9c1`.

| Rayon workers | Before Scalar | Final Scalar | Before NEON | Final NEON |
|---:|---:|---:|---:|---:|
| 1 | 34.46 (32.39–37.72) | 32.90 (30.87–35.83) | 34.51 (32.13–36.26) | 27.65 (26.46–28.05) |
| 8 | 11.88 (11.63–12.17) | 10.76 (10.71–11.60) | 11.88 (11.56–12.92) | 8.99 (8.74–9.19) |

Before the clearance distance packets, the mold fixture gave these
release medians in milliseconds (scalar / NEON).

| Workload | 1 Rayon worker | 8 Rayon workers |
|---|---:|---:|
| Axial grid | 2,168 / 2,206 | 327 / 339 |
| Directional locate | 2,729 / 2,443 | 387 / 355 |
| Push fibres | 655 / 657 | 97.8 / 99.2 |
| Pose clearance | 572 / 544 | 75.1 / 69.9 |

For 600 snapshot engagement poses, the new batch took 3.54 ms with one
worker and 0.60 ms with eight. Main at `f49af44` took 3.74 and 3.72 ms
using the per-pose API in input order.

The release timing tests report alternating medians and check equivalent
outputs. Repeat with `RAYON_NUM_THREADS=1` and `8`.

```sh
cargo test --locked --release -p chipwise-contact --test locate_mold mold_contact_backend_timing -- --ignored --nocapture
cargo test --locked --release -p chipwise-stockview --lib stock_pose_backend_timing -- --ignored --nocapture
cargo test --locked --release -p chipwise-cam --lib sample_contact_backend_timing -- --ignored --nocapture
```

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

### Barrel circle segments

`Locator::new` uses an accelerated directional solver for off-axis circular
cutting bands on barrel cutters. This includes the tangent and taper
flanks and the lens blend. The lens's central spherical arc uses the
existing sphere equations. Axial locate and `Locator::from_profile` use the
regular solvers.

For an edge, the sweep plane cuts the meridian along an affine line on
each side of the spindle axis. Intersecting that line with the meridian
circle gives trial points for the chord endpoints. Differentiating the
circle and the resulting chord gives Newton steps for the cast extrema.
Vertex casts use the radial ray's closest point as a trial interior
witness and the analytic signed-gap derivative for Newton steps. The
same signed gap or derivative as in the reference solver verifies
each bracket. Grazing and numerically unresolved trials fall back to
the bracketed solver.

The ignored timing test casts single poses against an exported blade
mesh. It checks the fast and reference results within the locate
tolerance, alternates solver order and reports the median of seven runs.
On a Ryzen 9 5950X with the optimized CI profile, 604 blade poses took
432.3 ms with the accelerated solver and 505.7 ms with the reference
solver, a 1.17× speedup. Across 3,072 differential poses, the largest
travel delta was 6.5 × 10⁻¹⁴ mm.

```sh
nix develop ~/src/github.com/gardnervickers/chipwise -c cargo run --profile ci -p chipwise-camcheck -- stl --case coupon/turbine-blade/ball4 --out /tmp/chipwise-barrel-contact-blade.stl
nix develop ~/src/github.com/gardnervickers/chipwise -c env CHIPWISE_BLADE_STL=/tmp/chipwise-barrel-contact-blade.stl RAYON_NUM_THREADS=1 cargo test --profile ci -p chipwise-contact --lib barrel_locate_blade_timing -- --ignored --nocapture
```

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

### Accessibility maps

`clearance::accessibility_map` takes a scene, a complete tool assembly, and a
batch of `AccessPoint`s. Each point gives an outward normal and an optional
fixed part-frame offset to the programmed tip. `MapOptions` configures the
angular cone about the normal, target cap radius, and distance tolerance.
The defaults are a hemisphere, a 2° cap radius, and 0.003 mm. A zero-width
cone queries the exact normal only. The angular resolution ranges from 0.5°
through 180°.

The grid starts with the eight faces of an octahedron. Great-circle edge
midpoints split each triangle into four. Roots have stable IDs and two bits
per subdivision encode the child. A triangle's largest corner angle encloses
the projected spherical triangle in a cap. The map skips caps disjoint from
the normal cone and uses the cone again when looking up an exact direction.

- `Clear` means the clearance lower bound is nonnegative throughout the
  cell. A separating plane or a center-pose bound can prove this. Rotating
  an axially symmetric solid by at most `a` around the programmed tip moves
  each of its points by at most `2 R sin(a/2)`, where `R` encloses the
  solid around the tip. The center certificate pays this distance plus
  roundoff. The boundary field and coherent closed-source probe distances
  are 1-Lipschitz. For open sources the clearance calculation also accounts
  for possible occupancy changes using their certified exterior radii.
- `Blocked` provides an actual clearance-violation witness at the cell
  center. A witness outside the intended contact ball can stop subdivision
  early if it remains negative after adding the cap's travel bound.
- `Unknown` is a cell at the requested resolution without either proof.
  `certified_margin` can also use an independently checked cell center or
  exact normal. These point certificates cover only that direction.

The cutting exception is the same fixed contact ball as in `accessibility`.
With a zero tip offset it remains invariant in the tool frame, so burial
probes on clipped tool material can track the same rigid rotation. With a
nonzero offset, or cutting removal volumes, the point query still checks
exact samples and the map needs an enclosing-plane proof for an entire
cutting cell. A conservative result can leave nearby directions unresolved.
Custom obstacle sources must represent a fixed snapshot, return their
complete modeled boundary, and enclose their occupied material in their
bounds when providing the closed-source signed-distance guarantee.

The returned work counters track evaluated, refined, cone-pruned, and reused
cells. Mask-independent plane certificates can transfer to the next point
after debiting its tip translation. Batches use fixed chunks and stable
traversal order. The cell and counter data are independent of Rayon thread
count. Maps describe clearance of stationary poses, so interpolation and
lowered machine motion still require swept checks.

## WP-11 level sections

`LevelContact` applies allowance once, in the programmed tool frame, and
queries the full offset solid, including the sides, shoulders, and implicit
top cap. For a unit axis `u` and perpendicular unit direction `d`, the tip is
`g + t d`. The result is the sorted union of closed contact intervals over the
requested travel range. Only intervals with strictly penetrating interior
contribute. Isolated contact and a flat cutter resting exactly at floor height
are free. A finite interval ends at contact, or on the exterior of its
numerical bracket. A clipped interval may end at a travel limit inside
material. The penetration sign uses a roundoff guard. The travel refinement
tolerance, exposed by `LevelContact::numerical_tolerance()`, is at most
1e-6 mm and uses at most one quarter of the contact share. The rotary chart
uses a separate angular travel bracket sized at one percent of the share
and reports the larger of its axial and angular refinement tolerances.
Penetration and travel refinement measure different quantities. At a
grazing floor, lowering the programmed tip by 1e-6 mm can block a fibre
whose endpoints still use physical contact.

### Translating fibres

The BVH gathers overlapping triangle bounds in packets of nearby parallel
fibres. A triangle is then tested in the local frame with travel along X.
Line and outer-arc bands enclose convex filled slabs. Intersecting a convex
triangle with a translated convex slab gives one interval of travel. The
directional vertex, edge and facet equations provide both support parameters,
including the artificial caps of each slab. To test strict overlap, project
the triangle perpendicular to travel. At each height the smallest absolute
lateral coordinate lies either on the axis or along an edge. The full
segment of the axis inside the projected triangle participates, including
when both of its endpoints lie beyond the slab. Checking that segment, the
clipped edges, and their stationary radial gaps gives the exact maximum
overlap in the open slab, up to roundoff. A triangle confined to a physical
shoulder plane can penetrate only inside the smaller radius of the adjoining
slabs. A proven overlap with a missing support is unresolved. For circular recesses, a chord and a tangent give
outer and inner frusta. A sampled disc or an inner frustum supplies feasible
travel. Subdivide a slab whose outer range extends beyond the feasible union
by more than its travel refinement allocation. This preserves disjoint
intervals from concave meridians. A failed bracket remains in
`Fibre::unresolved`.

For a closed shell with outward-facing triangles, an interior cutter point
classifies each gap in the surface intervals, including the gaps at both
range limits. If it is inside, the cutter still intersects material even
when it crosses no triangle. This uses the BVH generalized winding threshold
of 0.5, which is insensitive to small seams away from the threshold and
covers the measured mold fixture. A deliberately open surface still
contributes its two-sided triangle intervals. It has no unique solid
interior. Any additional material classification follows the same winding
threshold and can depend on the missing boundary. The planar gap test assumes
the interior probe cannot cross a winding transition inside one surface gap.
Tessellation and any physical difference caused by gaps in the supplied
surface remain outside the numerical travel bound.

### Charts and rotary fibres

- `PlanarLevel` uses the chart's X and Y directions and a signed position
  along its +Z. The axis is the part-frame image of +Z. Arbitrary tilted
  frames use the same solver in both directions.
- `CylinderLevel` uses axial millimetres `x` and arc length `s` at the
  reference radius `R`. Its period is `2πR`. The seam radial and right-hand
  rotation about the supplied rotary axis define the lift. The tool points
  radially outward. Fixed-`s` fibres translate along the rotary axis and use
  the planar narrow phase. Fixed-`x` fibres rotate the tool. `new` uses the
  level radius as its reference. `from_chart` keeps the shared geometric
  chart's reference radius when applying a depth offset.

The rotary chart caches triangles projected into an axial, tangent and
radial frame. A fibre reuses only triangles within the cutter's
axial reach. The rotary axial coordinate stays fixed. For a span of
half-angle `δ ≤ π/2`, the remaining coordinates move by sine and sag terms.
For a band with radial reach `r` and `B = max |R + z|`, the midpoint bounds
are `ΔY ≤ B sin δ + r (1 − cos δ)` and
`ΔZ ≤ r sin δ + B (1 − cos δ)`. For a triangle at invariant axial
separation `D`, these motion bounds can use the tighter tangential reach
`sqrt(r² − D²)`. Penetration witnesses must lie inside the physical end
caps over the full span. Line frusta, outer-arc tangents and
inner-arc secants enclose the meridian over each tested axial slab. The
solver first tests separating support planes across the swept band. It
then clips the triangle to the enlarged slab and verifies an affine radial
separator at every corner. The minimum radial norm minus the affine radius
proposes that separator or an intersection witness. A fixed triangle point
certifies blockage only when its full bounded orbit lies in the tool interior. On a closed shell a
surface-free span uses one winding query for burial because an interior
probe cannot cross a triangle. On an open shell the burial certificate
also uses winding slack from the swept boundary edges.

The WP-12 fallback uses signed distance with the motion bound
`ρ |Δs|/R`, where `ρ = hypot(max(|r + z_low|, |r + z_high|), r_max)`
and `r` is the physical level radius.
A ball nose with a cylindrical shank can use the existing sphere and
cylinder distance certificates. The solver bisects inconclusive spans
and accepts a bracket between opposite certified phases once it fits the
travel tolerance. It keeps the free-side endpoint. Separate work limits for
pieces of the turn keep an inconclusive span from consuming the rest of a
fibre's refinement budget. Uncertified spans retain their own ranges.

### Generic curved fibres

`ChartLevel` lifts any `chipwise_geom::ChartGeometry` at a specified depth
and evaluates an `AxisField` at the lifted pose. For a single fibre,
`LevelContact::chart_fibre` returns the same `Fibre` without building a
level. The range is continuous in either coordinate, including across a
periodic seam. `LevelChart::periods` uses the geometric chart's vector
periods and its principal branches start at zero. `LevelChart::period`
remains the Y-period accessor.

The chart supplies a bound on tip speed over the interval. A varying axis
field supplies a certified angular rate in radians per unit of the
varying coordinate. Every cutter point moves from its midpoint pose by at
most the tip travel plus the angular travel times the cutter's maximum
distance from the tip. This matches points under the minimum rotation of
the axisymmetric cutter. Roundoff is included in the displacement bound.
The signed-distance clearance and penetration radii certify the full
interval when they cover that displacement. Open shells also require the
existing winding certificate. Inconclusive intervals are bisected.
Missing motion bounds, near-grazing spans and spans that exhaust
refinement remain in `Fibre::unresolved`, including any boundary where
neither phase covers the full interval. The endpoint guard extends
uncertainty onto the free side of a boundary by the corresponding
translating or rotary endpoint tolerance. This covers the conservative
boundary brackets used by the analytic solvers. A planner must account
for both `blocked` and `unresolved` before using the complement.

### Loop extraction and certification

The builder weaves exact blocked transitions from two families of grid
fibres. It subdivides mixed cells, reuses shared edge crossings, and probes
the centre of a small saddle to choose its connectivity. A cell's maximum
distance from its corners to its chord bounds the deviation of a boundary
arc connecting its two crossings inside that cell. On a planar chart
additional straight fibres can certify the same arc inside a rectangle
around the contact chord. On a periodic chart, a chord spanning opposite
edges can use two parallel fibres bounding a strip. Barrier fibres must
have a uniform phase, with consistent phases at the cell edges. The
certificate includes endpoint error and the bound from the rectangle or
strip. Other charts can use the cell bound alone.

The maximum initial grid spacing is the smaller of `initial_spacing` and
`min_feature / 2`. A component or hole whose projection has width greater
than this spacing in either chart coordinate meets an initial fibre. This
guarantees an intersection with the grid for a disc wider than that
spacing, independent of its position. A smaller feature is discovered if
it crosses one of the initial or adaptive fibres. A homogeneous cell can
hide a component or a lobe wholly within the cell, including a feature that
only grazes the grid. The chord certificate applies to resolved arcs under
the feature assumption that homogeneous cells contain no such hidden
boundaries. A later chart can supply a whole-cell occupancy certificate via
`cell_status`. Choose the feature scale for pockets, bridges and cusps that
the strategy needs to resolve. Uncertain fibre spans, inconsistent topology
and exceeded refinement limits are returned as `UnresolvedSpot` bounds.
The builder retries an inconclusive adaptive cut while preserving its parent
edges. An unmatched chain leaves disjoint closed loops available. Planar
regions are withheld when any spot remains unresolved.

Each loop has blocked material to its left. Planar outer boundaries are
CCW and holes are CW. `parent` indexes the immediate enclosing boundary.
The rectangular planar domain clips both regions. Domain edges represent
clipping. The planar complement is assembled directly from the shared
contact chords and the remaining domain edges. Periodic loops retain continuous lifted chart coordinates,
including those crossing the seam. A winding loop ends exactly one signed
period from its start for a simple winding boundary. Oppositely directed
winding boundaries enclose a band. A contractible loop inside such a band
can reference the lower-X winding boundary. Periodic regions are represented
by the loops and their phases, since `Region2` represents planar topology.
Loop extraction supports Y-periodic charts. A generic chart can supply a
metric stretch bound with `ChartLevel::with_metric_stretch` to convert the
cell bound into part-frame distances. A uniform metric supplies it
automatically.

The part-frame `Polyline3` and its matching tool axes close exactly.
The cylinder's tip lift adds at most `r (Δs/R)² / 8` to a chord's bound,
from the second derivative of the circle. Here `r` is the level radius
and `R` is the reference radius. The reported maximum
includes this lift and endpoint error against the supplied mesh. Record it
in the Contact share of the `ToleranceBudget`. Tessellation and downstream
tool-axis interpolation use their own shares. A chord bound permits small
signed excursions on either side. Waterline still checks the swept path and
any further fitting or interpolation before emitting machining moves.

### API and consumers

| Entry point | Contract |
| --- | --- |
| `LevelContact::new` / `LevelContact::from_profile` | Prepare the retained part and the allowance-expanded cutter. |
| `LevelContact::blocked_fibres` | Batch complete translating intervals in guide order. Inspect `unresolved` as well as `blocked`. |
| `LevelContact::blocked_at` | Classify one full-envelope pose. |
| `PlanarLevel` / `CylinderLevel` | Prepare the analytic fast paths. Use `from_chart` for the standard chart metadata and a depth. |
| `ChartLevel::new` / `LevelContact::chart_fibre` | Adapt a chart geometry and axis field or query one certified fibre directly. |
| `LevelChart` | Provide both coordinate fibre directions, point occupancy, pose, periods and lift bounds for loop extraction. |
| `build_level` | Extract chart and part-frame loops, explicit nesting, planar regions and diagnostics. A periodic domain spans one complete period in Y. |
| `build_level_stack` / `build_level_stack_with_domains` | Build charts in parallel in input order. The latter accepts each cylinder's own period and domain. |

- **WP-22** can implement a `LevelFamily` on these charts, use the planar
  `free` region for the centre domain, and construct the periodic
  `ChartRegion` from continuous lifts, winding, and a chart-point phase
  query. Stock and shell metrics enter through `AdaptiveSection`.
- **WP-25** can build the protected planar sections as a stack, intersect the
  free centre domain with stock and the operation extent, and refine or
  reject unresolved levels before planning contact-sensitive passes.
- **WP-26** can use the directed loops, nesting and chart lift at each
  waterline, including explicitly selected flat heights. Choose a domain
  outside the intended cut so its clipping edges stay out of the waterline
  paths.

Release timings and invocation are in the
[WP-11 timing fixture](tests/fixtures/level/timing.md).
