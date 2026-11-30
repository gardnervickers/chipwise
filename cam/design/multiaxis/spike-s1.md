# S1 distance fields for scallop finishing

## Recommendation (decides WP-27)

Reviewed 2026-11-30 against the brief, the committed results and a cloud rerun of the test suite. The mold timing table and crest figures below were checked against the JSON (for example `work-bridged-mesh` 0.7416 and `work-bridged-h2` 0.7404).

**WP-27 builds its scallop field with fast marching directly on the triangle mesh, after a mandatory refinement step that subdivides the working mesh to about one stepover per edge.** Neither the heat method nor the narrow-band grid is ported. `faer` stays out of the production crates.

Why:

- **Refinement matters more than the solver.** On the raw mold tessellation, a 211.5 mm² floor face (27% of the region) is built from 34 triangles whose vertices all sit on the region boundary, so every solver returns zero over the whole face. Subdividing the original facets without moving the surface (46,659 to 165,174 triangles) removes that gap for every solver. This becomes a T1 `chipwise-geom` operation. Isotropic remeshing that changes geometry stays T2.
- **Mesh marching ties on cusp and wins on cost.** On the stitched, refined mold, mesh marching, the intrinsic-Delaunay heat method (H2) and second-order narrow-band marching all put about 74% of the fitting area within ±20% of the requested crest, with residual p95 about 9.4 µm. Mesh marching computes both field passes in 0.19 s against 0.87 s for H2, and needs no sparse solver.
- **The narrow band fails silently.** It jumps across a 1 mm fin (22.8 mm p95 distance error) and drifts across sharp creases. Surface connectivity, which mesh marching uses, cannot leak like that.
- **Generality.** The same field works on the rotary lobe (closed tube, no seam) and with a tilted bull nose, provided the tool enters through the swept cutter envelope: about 96 to 99% crest compliance on the tilted ramp, against 0 to 3% when the effective radius comes from a normal section. A weighted metric (isotropic, two passes) lifts the ramp from 86.8% to 97.9% within ±20%, against 61.3% for a parallel raster. An anisotropic metric was analysed, not built.

How firm: moderate. H2 is clearly more accurate on a well-shaped sphere (0.0007 against 0.0202 mm distance error at 4x refinement), so it stays a comparator in the spike. If contour jitter on smooth curved surfaces becomes the limiting gate, revisit it.

Gates and open items that WP-27 inherits:

1. **Redefine the ±20% gate.** Pointwise cusp is the wrong measure: ideal passes put only about 10.6% of the area inside the band. Measure inter-pass crests, coverage and penetration instead (plan 6.2's scallop oracle needs this rewording).
2. **Selective refinement.** Blanket subdivision explodes on strip meshes (198 to 493,632 triangles). Refine only where an edge exceeds the stepover.
3. **Seams.** 39 partial seam matches on the mold remain unresolved by geometry alone. Seam stitching is a tolerance-checked T1 import step that uses CAD face provenance.
4. **Pre-solve checks.** Seed reachability per component, non-manifold edges, and coverage after extraction, as in the failure catalogue below. Most failures were silent.
5. **Fallback.** Slope-corrected constant stepover on a valid chart when field or extraction checks fail.
6. **Timing.** The field and guide stages fit well inside the 20 s mold gate, but contact, clearance and linking were not included and still need an integrated timed run.

The rest of this document is the spike's method, measurements and analysis as written during the run. Codex's own five-point summary follows.

1. Make a stepover-resolved working mesh mandatory in T1. Preserve the tessellated surface with conforming subdivision and budget any seam snap separately.
2. Start WP-27 with direct triangle fast marching and bounded obtuse unfolding for its cost, connectivity and accuracy on the oblique controls.
3. Keep H2 as a comparator. It gives materially lower truth-based contour error on the sphere. Keep `faer` in the spike.
4. Use the swept cutter envelope with tilted tools. Define the ±20% gate on inter-pass crests and add explicit coverage and penetration limits.
5. Check seam identity, component reachability, local tool fit and front coverage before posting. Retain slope-corrected stepover on a valid chart as the fallback.

On the stitched working mold, H2 and direct mesh marching give
74.0% and 74.2% fitting-area
crest compliance, with area residual p95 of 9.47
and 9.48 µm. These are effectively tied at the resolution of
the replay and fit proxies. The two field passes take 0.186 s for mesh marching and
0.865 s for H2. The choice rests on truth-based
jitter and level offset on the coupons, cutter replay,
robustness, runtime and dependencies. The Eikonal residual favors direct
marching by construction and carries no independent ranking weight.
F2 reaches 74.0% fitting crest compliance on the same mold. Its
wide-band fin error of 22.9859 mm p95 is a silent topology failure.

## Mold diagnosis

The fixture has 169,544 triangles. Use the region tools to select cavity
face IDs 2, 6–8 and 17–22, then retain triangles up to 50° from horizontal
with respect to +Z. The normal working import welds at 0.005 mm and drops
collapsed and zero-area facets. [Cavity and excluded walls](../../spikes/s1-scallop/results/mold/region.svg) · [Weld sweep](../../spikes/s1-scallop/results/mold/weld-sweep.json).

The selected region is 775.641 mm². Face 8 is the planar
floor reachable by the 3 mm-radius ball near (30, −22, 23) mm. Its 34 original triangles
cover 211.526 mm², all with three source vertices.
Every solver, including H1 after transfer, measures the entire face
numerically zero to 10⁻⁹ of a contour interval. The common field
representation forces that result. The whole raw region has 212.738 mm² of source-only facets,
and 661.162 mm² on triangles with an edge longer than one 0.489898 mm pass.
Faces 6, 7, 20 and 21 are entirely on triangles with edges above 1 mm.
The earlier S1 diagnosis attributed too much of the missing floor to
contact and seam ambiguity. The measured representation limit accounts
for the broad fit-qualified gap.

| Mold mesh control | Triangles | All-source mm² | Long low-span mm² | Prep s | Planner s | Largest no-entry mm² | Fit residual p95 µm |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| mesh | 46659 | 212.738 | 226.140 | 0.240 | 0.334 | 95.64 | — |
| true-mesh | 46659 | 1.213 | 219.112 | 0.239 | 0.334 | 95.64 | — |
| bridged-mesh | 46751 | 1.213 | 218.353 | 0.291 | 0.386 | 95.64 | — |
| work-mesh | 165174 | 0.855 | 0.000 | 0.318 | 0.622 | 0.00 | 9.22 |
| work-true-mesh | 165174 | 0.811 | 0.000 | 0.318 | 0.627 | 0.00 | 9.26 |
| work-bridged-mesh | 165273 | 0.811 | 0.000 | 0.372 | 0.674 | 0.00 | 9.48 |

Mold replays use the same original facets, face normals and true-limit
boundary band. The true-only experiment removes suspected
seam edges from the source without changing the mesh. Raw true-only saves
face 8 from an artificial zero but its native triangles still carry
less than a quarter-step variation across almost the entire floor.
Subdivision alone restores a usable field and removes the raw fitting
no-entry gap in the mesh replay. Bridge and filter change the source
problem separately.

The raw edge map labels all 1,425 selected boundary edges. Two exposed
edges are candidates when their opposed directions, overlap and
separation agree. The threshold is 0.01 mm, with a 90% covered-edge
requirement and a direction cosine of 0.98. There are 101 seam
candidates (8.862 mm), 1,324 true-limit candidates (170.788 mm), and 39
partial matches left with the limits. The pairing receipt contains 64
different-face pairs and 24 same-face pairs. The bridge inserts boundary
vertices where one side has a T-junction, retriangulates the touched
facets, and snaps paired vertices within tolerance. It stitches 68
subedge pairs with 36 inserted edge vertices, leaves 1,325 exposed
edges, and moves a vertex at most 0.002818 mm. One full seam candidate
remains. True B-rep topology and interval-level correspondence could
resolve the partial matches. Some intentional thin gaps can be
geometrically indistinguishable from a tessellation seam.
[Boundary map](../../spikes/s1-scallop/results/mold/boundary-map.svg),
[edge IDs, face IDs and coordinates](../../spikes/s1-scallop/results/mold/boundary-map.json).

## Common working mesh and cutter fit

The working-edge cap is one nominal stepover. Subdivision inserts
midpoints on the original facets, reuses each midpoint for both sides
of a shared edge, and inherits face IDs and source segments. Existing
vertices stay fixed and each output facet lies on an input facet.
Bridging, when selected, is a separate tolerance-consuming step before
subdivision. The benchmark refines once before calling any field solver.
All isolines use marching triangles on those same working facets. The
shared extractor chains indexed intersections, closes loops, drops and
counts pieces under 0.10 mm and resamples guides to at most 0.01 mm
per chord. It reports tangent kinks, discrete curvature radius,
and area beyond the last supported level. H1 and the quarter-edge
reference retain their separate inner remesh and transfer.
The refined mold references use both H2 and mesh marching on that inner
remesh. Compare all candidates at the same working indices.

- H0 uses lumped mass and the ordinary cotangent stiffness, a short
  implicit heat step, unit heat gradients and a Poisson projection.
- H1 splits, collapses, flips and relaxes an extrinsic mesh while
  projecting to the original BVH. It transfers values back to the
  common working mesh by barycentric interpolation.
- H2 mollifies intrinsic lengths and flips Delaunay hinges before
  assembling heat and Poisson. Vertex positions and output indices
  stay fixed. The implementation requires manifold edges.
- F marches on a hashed lattice band with configured half-width.
  Each active node keeps its nearest facet and barycentric coordinates
  for speed interpolation. A band node whose projection is within
  one voxel diagonal of an eligible source segment or point receives
  an initial distance in the local metric. Six-neighbor marching
  uses first- or second-order upwinding. Interpolation transfers
  back to the working vertices. The lattice can cross gaps between
  nearby sheets or around a region boundary.
- Mesh marching advances an accepted front along the surface
  triangulation and uses bounded hinge unfolding for obtuse faces.

| Mold field | Field s U+W | Planner s | Peak RSS MiB | Fitting crest % | Fit residual p95 µm | Largest no-entry mm² | Weighted grad abs p95 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| h0 | 0.466 | 0.906 | 225.3 | 73.5 | 9.50 | 0.00 | 0.145 |
| h1 | 0.626 | 1.067 | 179.7 | 66.2 | 9.88 | 0.00 | 0.305 |
| h2 | 0.871 | 1.309 | 214.6 | 74.4 | 9.41 | 0.00 | 0.126 |
| f | 0.199 | 0.638 | 123.0 | 47.0 | 8.69 | 0.00 | 0.226 |
| f2 | 0.200 | 0.634 | 117.5 | 76.7 | 9.13 | 0.00 | 0.233 |
| mesh | 0.187 | 0.622 | 152.1 | 77.1 | 9.22 | 0.00 | 0.087 |

These rows use all exposed selected-region edges as sources. The
stitched and filtered alternative is below.

| Mold field | Field s U+W | Planner s | Peak RSS MiB | Fitting crest % | Fit residual p95 µm | Largest no-entry mm² | Weighted grad abs p95 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| h0 | 0.471 | 0.961 | 198.2 | 47.9 | 27.49 | 1.96 | 0.579 |
| h1 | 0.609 | 1.107 | 176.0 | 65.6 | 9.82 | 0.00 | 0.281 |
| h2 | 0.865 | 1.349 | 217.0 | 74.0 | 9.47 | 0.00 | 0.113 |
| f | 0.196 | 0.681 | 117.8 | 47.8 | 8.48 | 0.00 | 0.214 |
| f2 | 0.198 | 0.687 | 118.2 | 74.0 | 9.41 | 0.00 | 0.216 |
| mesh | 0.186 | 0.674 | 195.6 | 74.2 | 9.48 | 0.00 | 0.076 |

| Reference | Working triangles | Inner triangles | Field s | Planner s | RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| refined | 46659 | 112640 | 2.307 | 2.568 | 231.0 |
| refined-mesh | 46659 | 112640 | 2.005 | 2.264 | 226.2 |
| work-refined | 165174 | 112986 | 2.557 | 2.935 | 282.9 |
| work-refined-mesh | 165174 | 112986 | 2.260 | 2.631 | 259.1 |
| work-bridged-refined | 165273 | 112902 | 2.554 | 2.980 | 281.8 |
| work-bridged-refined-mesh | 165273 | 112902 | 2.248 | 2.677 | 258.1 |

The reference runs measure consistency against finer inner discretization.
The mold uses consistency checks in place of an analytic field oracle.
Transfer back onto original raw vertices shares their representation
blind spot. The subdivided
references retain more information on the working vertices.

The independent oracle uses the original selected facets and a 0.25 mm
no-entry cutoff. Local fit is based on analytic planar faces and a
same-face two-scale curvature fit elsewhere. The quadratic fit uses
0.25 and 0.50 mm probes, accounts for the surface metric, requires
2 µm residual RMS or better, and compares maximum concave curvature
to 1/R with a 0.02/mm uncertainty margin. The common sample area is
642.8 mm² classified fitting, 85.6 mm²
too tight, and 47.3 mm² uncertain. The fit estimate
tests the local normal-offset geometry. Penetration in the actual
sampled sweep is a separate observation. The largest raw uncovered
patch is entirely fitting face 8. The largest patch covers 95.64 mm², centered at (30.001, -22.000, 23.000) mm.
After subdivision, finite above-budget patches are distinct from
no-entry patches. The largest patch covers 0.60 mm², centered at (26.206, 4.008, 28.416) mm.
This finite patch is on the round cavity, face 17, and remains
fitting by the local estimate. Its exact cause is unresolved.
The stitched H0 replay still misses a fitting patch on face 17.
The largest patch covers 1.96 mm², centered at (14.914, 9.514, 31.642) mm.
H2 and mesh marching reach that region on identical geometry and
source masks. The contrast isolates the H0 solver and its derived
spacing field from common mesh support and local cutter fit.
[H0 stitched coverage](../../spikes/s1-scallop/results/mold/work-bridged-h0.svg).
[Raw coverage](../../spikes/s1-scallop/results/mold/mesh.svg),
[subdivided coverage](../../spikes/s1-scallop/results/mold/work-mesh.svg),
[stitched coverage](../../spikes/s1-scallop/results/mold/work-bridged-mesh.svg).

## Analytic controls and local accuracy

The radius-30 cap uses exact great-circle distance for rim and apex
sources. The R8 blend ramp uses exact developed length and a developed
plane point at (41.713, −6.271) mm for the oblique case. The lobe
is a radius-9 cylinder offset 2 mm inside the specified polar
description. The closed rotary end-edge distance is axial. The oblique
case uses the point at (7.383 mm, 0.381 rad), with exact shortest wrapped
circumferential displacement and developed Euclidean distance. The
display seam has no role in either solve.

Distance p95 in mm on the primary mesh of each coupon. Point variants use
well-shaped input.

| Primary field | H0 | H1 | H2 | F1 | F2 | Mesh |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| sphere | 0.0303 | 0.0975 | 0.0177 | 1.7033 | 0.4500 | 0.0112 |
| sphere-apex | 0.0458 | 0.1736 | 0.0288 | 1.9684 | 0.4753 | 0.0329 |
| ramp | 0.0078 | 0.0667 | 0.1218 | 3.3494 | 0.2929 | 0.0005 |
| lobe | 1.8810 | 0.0178 | 0.1305 | 0.0000 | 0.1225 | 0.0000 |
| ramp-point | 0.5040 | 0.3251 | 0.5040 | 2.4998 | 0.2958 | 0.3438 |
| lobe-point | 0.3928 | 0.3301 | 0.3928 | 1.6601 | 0.3895 | 0.2762 |

Regular CAD-like grids from round 1 stay as controls. The strip ramp has
two triangles per flat and full-width strips over the R8 bends. The
strip lobe has full axial length per facet. The cap uses curved-face
fan bands, retaining sampled sag within 0.003 mm. Opened and closed strip
conditions use the same exact weld, so the 0.004 mm opening is the variable.
Closed controls replay the cutters before and after shared subdivision.
Opened controls measure the field and isolines, with explicit failures
where a cut splits off an unseeded component.

| Input | Triangles | <1° % | <5° % | Obtuse % | Longest mm | Sampled sag mm | Mesh planner s | RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| mold raw | 46659 | 6.7 | 61.5 | 33.5 | 23.827 | — | 0.334 | 70.2 |
| ramp strip | 198 | 97.0 | 97.0 | 0.0 | 50.000 | 0.00182 | 0.005 | 42.2 |
| ramp subdivided | 493632 | 54.9 | 80.6 | 25.9 | 0.469 | 0.00182 | 1.016 | 340.7 |
| lobe strip | 960 | 83.3 | 100.0 | 0.0 | 20.004 | 0.00209 | 0.011 | 17.4 |
| lobe subdivided | 699840 | 57.8 | 90.8 | 28.9 | 0.407 | 0.00209 | 1.582 | 472.5 |
| sphere strip | 79212 | 14.6 | 51.6 | 81.9 | 0.788 | 0.00259 | 0.182 | 97.1 |
| sphere subdivided | 239568 | 12.0 | 45.6 | 40.1 | 0.477 | 0.00229 | 0.498 | 209.2 |

The two strip extrusions deliberately have a worse angle histogram than
the mold. Their key common property is the lack of interior support
across a long facet. The working mesh caps length without promising
isotropic angles. It turns the 198-facet ramp into 493,632 facets
and the 960-facet lobe into 699,840. A production geometry stage needs a
growth bound and selective constrained refinement or CAD re-tessellation
for such extreme strips. The one-stepover construction is the common
experiment. Its measured growth makes selective refinement a production
requirement.

On the ramp strip, mesh arrival p95 is already about 0.0005 mm in both
representations. Its weighted crest area in tolerance rises from
66.3% to 99.3% after subdivision. Accurate vertex distances did not establish accurate cutter
coverage. On the aligned lobe, both F1 and direct mesh marching still
recover the axial solution. The oblique lobe and ramp points remove
that alignment advantage. Opening the lobe seams changes 40 closed rings
into 160 open pieces even though the local axial distance stays correct.
After opening the strip ramp, the heat and mesh marches flag four
unsourced components and F silently fills them.

The structured resolution controls grade the sphere near the apex and
rim and use regular grids on the ramp and lobe. The unstructured
controls jitter and stagger the ramp-point and lobe-point samples in
their developed planes with fixed seeds, use constrained Delaunay
flips subject to a 0.003 mm chordal budget, then lift to the analytic
surfaces. The lobe triangulates across the wrap. The three scales
double each nominal sampling interval. Within each scale all solvers
receive exactly the same vertices, topology and point source; heat
uses the same physical time at each m. Mesh marching has no m setting.
The new grids test sensitivity to one alternative tessellation,
including its interaction with source and boundary sampling.

The area-weighted Eikonal residual compares gradient length to one
in physical fields and to the local mean slowness in weighted fields.
A direct-marching update with two accepted neighbors enforces this
equation on its accepting triangle. The mold work-mesh relative
absolute median is 1.1e-15,
and the ramp mesh p95 is 2.6e-14.
Residuals near roundoff on aligned controls largely reflect that
construction. A good residual can coexist with biased level
locations. Use it to inspect stencils within a solver. Analytic
within-level jitter is the chord-weighted variation around each
contour’s median truth, and median truth minus the requested level
is its signed offset. The tables give p95 for both. Guide-vertex kink
counts are separate and are conditional on sampling and local facets.

The 4× good-sphere rim and apex jitters are 0.0071 / 0.0009 and
0.0549 / 0.0018 mm, mesh versus H2. The structured 4× ramp
and lobe point cases go the other way at 0.0630 / 0.2589 and
0.0435 / 0.1216 mm. Field rankings therefore depend on
source and geometry. The shared convergence table gives distance,
jitter and level offset with empirical orders.

The unstructured ramp has 23,424 to 374,784 triangles from 1× to 4×,
and the lobe has 12,320 to 197,120. Neither has triangles below 5°
at any measured scale. H0 and H2 are nearly identical on these
mostly Delaunay inputs. At 4×, H2 performs one intrinsic flip on
the ramp and none on the lobe.

On the unstructured ramp at m=1, H2 still has little distance p95
improvement (0.3290, 0.3249, 0.3444 mm). At m=4, it improves from
0.6436 to 0.2889 to 0.1302 mm, with observed orders 1.16 and 1.15.
At 4×, mesh marching gives 0.1126 mm distance and 0.0406 mm jitter
versus H2's 0.1302 and 0.1031 mm. H2 has the lower level offset,
0.0559 versus 0.0994 mm. The prior near-zero rate therefore persists
at m=1 on another triangulation, while a different diffusion
multiplier recovers a materially better rate.

On the unstructured lobe at 4×, H2 at m=4 and mesh marching tie
on distance p95 (0.1122 and 0.1124 mm). H2 has lower level offset
(0.0657 versus 0.1039 mm). Mesh marching has lower jitter
(0.0462 versus 0.0723 mm). H2’s distance orders are 1.02 and
1.04, with both point cases showing near first-order jitter
improvement at m=4. Mesh marching also has smaller jitter at 1×
and 2× on both cases. The default favors its more regular sampled
fronts and lower stitched-mold cost. These tests narrow the lead on
analytic distance and give a reason to retain heat as a comparator.
With one deterministic layout and three scales, the experiments
leave the source and boundary effects unresolved.

## Heat calibration and the two H1 defects

For each geometry and source set H0, H1 and H2 use the same physical
diffusion time `t=m·h²`. Here h is the mean edge length of the common
working mesh before remeshing or flips. In the conformal pass a
common area mean squared scale converts that physical time to the
metric used by the sparse solves. Default Neumann conditions are used.
Dirichlet, averaged boundary conditions, and legacy solver-local m=1
rows remain explicit controls.

| m | Finite solver/case pairs | Mean of absolute local gradient p95 |
| --- | ---: | ---: |
| 0.25 | 15 | 0.0956 |
| 1 | 15 | 0.0658 |
| 4 | 15 | 0.0856 |
| 16 | 15 | 0.1166 |

The calibration uses the two well-shaped sphere sources, regular CAD
ramp, well-shaped lobe point, and subdivided mold. Local gradient p95
has equal weight per solver/case pair. The common m=1 default minimizes
their arithmetic mean. Individual case optima vary. The exact same
raw mesh time can imply a larger effective m after intrinsic flips.
This heat-only calibration provides a common comparison setting.
Analytic distance and contour errors, replay and resource use decide
the cross-solver ranking. On the original ramp H2's p95 is
0.1218 mm with Neumann and
7.2576 mm with
Dirichlet. Absorption on the nonsource edges bends that front. On
the sphere rim the Dirichlet mask is empty, and the Poisson step
does not gain an extra boundary condition. This supports Neumann
for the main rows.

On the structured CAD tilted ramp, H1 used to split 19,200 input
triangles to the 800,000 cap before the first collapse pass. A
length-preserving short-edge pre-collapse on severe slivers lowers
the input to 14,134. The first split peaks at 632,832 and the remesh
finishes at 226,920. The target stays at 0.20 mm. The separate
full-length strip at a 0.20 mm target still exceeds both experimental
triangle caps. The nominal 0.49 mm raw ramp and lobe strips are
exercised in the matrix. A production preflight should estimate
split growth and handle long macro faces explicitly.

On the good sphere the unchanged H1 mesh separates solver error from
resampling.

| H1 isolation | Heat t mm² | Native p95 mm | Transferred p95 mm | Oracle-only transfer p95 mm |
| --- | ---: | ---: | ---: | ---: |
| legacy_local_m1 | 0.242131 | 0.121721 | 0.124047 | 0.002356 |
| common_m1 | 0.437747 | 0.070225 | 0.072331 | 0.002356 |

The remeshed source vertices agree with the analytic rim to floating
point precision. Most error is already present in the native heat
field on the changed triangulation. Matching time reduces one part,
and larger time in the same remesh reduces it further. The
common-time m=16 H1 good-sphere result reaches 0.0077 mm
after transfer. The exact-field transfer control is much smaller
than the default residual. The experiment distinguishes native
discretization and diffusion from boundary and transfer effects.

The round-3 good-sphere control fixes the inner target edge and
compares two choices of h. Common time is fair for comparing the
three heat operators at the same physical diffusion scale. Solver-local
time is fair for evaluating H1 as a deployed solver that chooses
diffusion at its remesh resolution. Refining the working mesh while
holding the remesh target fixed is a change in input and transfer
resolution, so neither series measures asymptotic H1 convergence.
At working resolutions 1×, 2× and 4×, the common-time p95 is
0.0723, 0.2287 and 0.5979 mm. Remesh-local time stays close to
0.240–0.253 mm², and the corresponding p95 is 0.1240, 0.0995
and 0.0969 mm. The sharp growth was a time-scale artifact. The
native-time errors plateau well above the H2 good-sphere errors.

## Generality and cusp acceptance

The unweighted field lives in the part frame and is independent of
tool orientation. The second pass evaluates local positive slowness
from a cross-feed direction estimated by the first field, signed
surface curvature and the tool’s cutting profile in the requested axis
frame. Heat scales intrinsic lengths; F scales local Eikonal speed and
mesh marching uses the conformal scale in its tentative updates. For a
ball and local quadratic patches, the nominal cross-feed spacing is
`sqrt(8c / (1/R_eff + k_surface))`, with positive signed normal curvature
on convex machining regions. Flag a nonpositive combined curvature and
route concave-tight areas to a smaller tool or a separate strategy.
The lobe’s periodic working mesh transports the front around the
surface independent of the unrolled plot seam. An axis policy can
later locate the guide curves for a rotary or 5-axis machine. The fixed bull axis is 20° off +Z toward
(+X+Y)/√2. Its normal-section radius on the flat is about 1.85 mm.
The swept support can move along feed, giving an effective cross-feed
radius of 6.85 mm there. On the repaired CAD tilted ramp, H1's weighted
scanline crest acceptance rises from below 0.1% with the normal
section to 98.7% with the swept envelope. For combined curvature form K, the local
sweep-envelope curvature in direction n is `1/(nᵀK⁻¹n)`; the corresponding
positive-definite tensor metric is `K/(8·cusp)`. Two-pass scalar weighting
freezes the direction from the unweighted field. A varying axis or
feed-dependent lead/lean can change the form as the direction changes.
The conformal pass materially improves ramp crests and the tilted
envelope improves crest height for every solver tested. On the stitched
mold the conformal result still leaves about a quarter of fitting area
outside the crest band. Test anisotropic propagation if the remaining
error is attributable to freezing cross-feed direction. The tensor
alternative's solve, accuracy and cost remain unmeasured.

The independent evaluator uses analytic placement or the original mold
facets and samples poses every 0.025 mm. Samples target eleven points
per nominal spacing along the surface. Extremely narrow local intervals
can be undersampled. The ball evaluator passes the closed-form plane
cusp test. The baseline uses an XY raster and independent Z drop on
the sphere, ramp and mold. Absolute area residual, crest height, and
surface penetration remain distinct. Tool contact and holder clearance
for real paths belong in WP-10 and the subsequent pipeline.

**The plan’s ±20% gate needs redefining.** At ideal uniform ball spacing
the pointwise residual ranges from nearly zero on the cut tracks to the
requested cusp at the crest. The quadratic small-cusp model puts only
about 10.6% of the area within ±20% of the request. Apply the gate to
inter-pass crest heights, and separately limit penetration, uncovered
area, and excursions above the cusp budget. Count unbracketed strips
against coverage. For structured analytic coupons the spike brackets
ridges between successive cut valleys. Mold and oblique point cases use a
spacing-scale tile maximum proxy. A production mold acceptance test needs
actual inter-pass crest association plus final located and linked poses.

## Solver sensitivity and cusp controls

### Heat diffusion multiplier and boundary condition

The sweep uses the same physical time for H0, H1 and H2 on each case. The time is t = m·h², with h the mean working-mesh edge length. Sphere, sphere-apex and lobe-point use the good meshes. Ramp uses the CAD-style mesh. Mold uses common subdivision with all region boundary seeds. The coupon columns are p95 absolute distance in mm. Mold has no analytic distance, so its rows show the area-weighted p95 absolute Eikonal residual as an internal heat diagnostic.

| Case | Solver | m = 0.25 | m = 1 | m = 4 | m = 16 |
| --- | --- | ---: | ---: | ---: | ---: |
| sphere | h0 | [0.0102](../../spikes/s1-scallop/results/sphere/h0-cal-m025.json) | [0.0071](../../spikes/s1-scallop/results/sphere/h0-cal-m1.json) | [0.0044](../../spikes/s1-scallop/results/sphere/h0-cal-m4.json) | [0.0029](../../spikes/s1-scallop/results/sphere/h0-cal-m16.json) |
| sphere | h1 | [0.2488](../../spikes/s1-scallop/results/sphere/h1-cal-m025.json) | [0.0723](../../spikes/s1-scallop/results/sphere/h1-cal-m1.json) | [0.0207](../../spikes/s1-scallop/results/sphere/h1-cal-m4.json) | [0.0077](../../spikes/s1-scallop/results/sphere/h1-cal-m16.json) |
| sphere | h2 | [0.0101](../../spikes/s1-scallop/results/sphere/h2-cal-m025.json) | [0.0073](../../spikes/s1-scallop/results/sphere/h2-cal-m1.json) | [0.0043](../../spikes/s1-scallop/results/sphere/h2-cal-m4.json) | [0.0029](../../spikes/s1-scallop/results/sphere/h2-cal-m16.json) |
| sphere-apex | h0 | [0.0582](../../spikes/s1-scallop/results/sphere-apex/h0-cal-m025.json) | [0.0487](../../spikes/s1-scallop/results/sphere-apex/h0-cal-m1.json) | [0.0463](../../spikes/s1-scallop/results/sphere-apex/h0-cal-m4.json) | [0.0462](../../spikes/s1-scallop/results/sphere-apex/h0-cal-m16.json) |
| sphere-apex | h1 | [0.3535](../../spikes/s1-scallop/results/sphere-apex/h1-cal-m025.json) | [0.1249](../../spikes/s1-scallop/results/sphere-apex/h1-cal-m1.json) | [0.0590](../../spikes/s1-scallop/results/sphere-apex/h1-cal-m4.json) | [0.0429](../../spikes/s1-scallop/results/sphere-apex/h1-cal-m16.json) |
| sphere-apex | h2 | [0.0571](../../spikes/s1-scallop/results/sphere-apex/h2-cal-m025.json) | [0.0478](../../spikes/s1-scallop/results/sphere-apex/h2-cal-m1.json) | [0.0454](../../spikes/s1-scallop/results/sphere-apex/h2-cal-m4.json) | [0.0454](../../spikes/s1-scallop/results/sphere-apex/h2-cal-m16.json) |
| ramp | h0 | [0.0217](../../spikes/s1-scallop/results/ramp/h0-cal-m025.json) | [0.0078](../../spikes/s1-scallop/results/ramp/h0-cal-m1.json) | [0.0029](../../spikes/s1-scallop/results/ramp/h0-cal-m4.json) | [0.0015](../../spikes/s1-scallop/results/ramp/h0-cal-m16.json) |
| ramp | h1 | [0.2545](../../spikes/s1-scallop/results/ramp/h1-cal-m025.json) | [0.0667](../../spikes/s1-scallop/results/ramp/h1-cal-m1.json) | [0.0183](../../spikes/s1-scallop/results/ramp/h1-cal-m4.json) | [0.0065](../../spikes/s1-scallop/results/ramp/h1-cal-m16.json) |
| ramp | h2 | [0.3910](../../spikes/s1-scallop/results/ramp/h2-cal-m025.json) | [0.1218](../../spikes/s1-scallop/results/ramp/h2-cal-m1.json) | [0.0342](../../spikes/s1-scallop/results/ramp/h2-cal-m4.json) | [0.0100](../../spikes/s1-scallop/results/ramp/h2-cal-m16.json) |
| lobe-point | h0 | [0.9669](../../spikes/s1-scallop/results/lobe-point/h0-cal-m025.json) | [0.3928](../../spikes/s1-scallop/results/lobe-point/h0-cal-m1.json) | [0.5210](../../spikes/s1-scallop/results/lobe-point/h0-cal-m4.json) | [1.0548](../../spikes/s1-scallop/results/lobe-point/h0-cal-m16.json) |
| lobe-point | h1 | [0.4423](../../spikes/s1-scallop/results/lobe-point/h1-cal-m025.json) | [0.3301](../../spikes/s1-scallop/results/lobe-point/h1-cal-m1.json) | [0.5150](../../spikes/s1-scallop/results/lobe-point/h1-cal-m4.json) | [1.0597](../../spikes/s1-scallop/results/lobe-point/h1-cal-m16.json) |
| lobe-point | h2 | [0.9669](../../spikes/s1-scallop/results/lobe-point/h2-cal-m025.json) | [0.3928](../../spikes/s1-scallop/results/lobe-point/h2-cal-m1.json) | [0.5210](../../spikes/s1-scallop/results/lobe-point/h2-cal-m4.json) | [1.0548](../../spikes/s1-scallop/results/lobe-point/h2-cal-m16.json) |
| mold | h0 | [0.3041](../../spikes/s1-scallop/results/mold/h0-cal-m025.json) | [0.1258](../../spikes/s1-scallop/results/mold/h0-cal-m1.json) | [0.2044](../../spikes/s1-scallop/results/mold/h0-cal-m4.json) | [0.2766](../../spikes/s1-scallop/results/mold/h0-cal-m16.json) |
| mold | h1 | [0.2923](../../spikes/s1-scallop/results/mold/h1-cal-m025.json) | [0.2982](../../spikes/s1-scallop/results/mold/h1-cal-m1.json) | [0.4001](../../spikes/s1-scallop/results/mold/h1-cal-m4.json) | [0.5957](../../spikes/s1-scallop/results/mold/h1-cal-m16.json) |
| mold | h2 | [0.1634](../../spikes/s1-scallop/results/mold/h2-cal-m025.json) | [0.1229](../../spikes/s1-scallop/results/mold/h2-cal-m1.json) | [0.2042](../../spikes/s1-scallop/results/mold/h2-cal-m4.json) | [0.2797](../../spikes/s1-scallop/results/mold/h2-cal-m16.json) |

The boundary sweep holds the primary diffusion multiplier fixed on the unsubdivided working meshes. Dirichlet absorbs heat on the nonsource boundary. Average combines the Neumann and Dirichlet heat solutions before normalizing their gradient. The sphere rim is itself the source, so its absorbing boundary is empty. The mold rows again show the absolute Eikonal residual.

| Case | Solver | Neumann | Dirichlet | Average |
| --- | --- | ---: | ---: | ---: |
| sphere | h0 | [0.0303](../../spikes/s1-scallop/results/sphere/h0.json) | [0.0303](../../spikes/s1-scallop/results/sphere/h0-dirichlet.json) | [0.0303](../../spikes/s1-scallop/results/sphere/h0-average.json) |
| sphere | h2 | [0.0177](../../spikes/s1-scallop/results/sphere/h2.json) | [0.0177](../../spikes/s1-scallop/results/sphere/h2-dirichlet.json) | [0.0177](../../spikes/s1-scallop/results/sphere/h2-average.json) |
| sphere-apex | h0 | [0.0458](../../spikes/s1-scallop/results/sphere-apex/h0.json) | [0.0442](../../spikes/s1-scallop/results/sphere-apex/h0-dirichlet.json) | [0.0446](../../spikes/s1-scallop/results/sphere-apex/h0-average.json) |
| sphere-apex | h2 | [0.0288](../../spikes/s1-scallop/results/sphere-apex/h2.json) | [0.0276](../../spikes/s1-scallop/results/sphere-apex/h2-dirichlet.json) | [0.0279](../../spikes/s1-scallop/results/sphere-apex/h2-average.json) |
| ramp | h0 | [0.0078](../../spikes/s1-scallop/results/ramp/h0.json) | [7.1784](../../spikes/s1-scallop/results/ramp/h0-dirichlet.json) | [0.5025](../../spikes/s1-scallop/results/ramp/h0-average.json) |
| ramp | h2 | [0.1218](../../spikes/s1-scallop/results/ramp/h2.json) | [7.2576](../../spikes/s1-scallop/results/ramp/h2-dirichlet.json) | [0.5971](../../spikes/s1-scallop/results/ramp/h2-average.json) |
| mold | h0 | [1.0000](../../spikes/s1-scallop/results/mold/h0.json) | [1.0000](../../spikes/s1-scallop/results/mold/h0-dirichlet.json) | [1.0000](../../spikes/s1-scallop/results/mold/h0-average.json) |
| mold | h2 | [1.0000](../../spikes/s1-scallop/results/mold/h2.json) | [1.0000](../../spikes/s1-scallop/results/mold/h2-dirichlet.json) | [1.0000](../../spikes/s1-scallop/results/mold/h2-average.json) |

### Narrow-band grid spacing, width and order

The distance columns are p95 absolute error in mm. The 1 mm fin control measures shortcutting between sheets. Mold has no analytic truth. Its active voxel count is for the unweighted band, RSS is the whole isolated process peak, and planner time is the median of three trials with no verification replay.

| Case | Grid row | Step h (mm) | Half-width w (mm) | Order | Distance p95 (mm) | Active voxels | Peak RSS (MiB) | Planner (ms) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| sphere | [f](../../spikes/s1-scallop/results/sphere/f.json) | 0.2449 | 0.3674 | 1 | 1.7033 | 115347 | 76.2 | 252.8 |
| sphere | [f2](../../spikes/s1-scallop/results/sphere/f2.json) | 0.2449 | 0.3674 | 2 | 0.4500 | 115347 | 82.1 | 258.5 |
| sphere | [f-coarse](../../spikes/s1-scallop/results/sphere/f-coarse.json) | 0.4899 | 0.7348 | 1 | 1.5946 | 29363 | 30.7 | 123.4 |
| sphere | [f-coarse-order2](../../spikes/s1-scallop/results/sphere/f-coarse-order2.json) | 0.4899 | 0.7348 | 2 | 0.3951 | 29363 | 30.9 | 124.1 |
| sphere | [f-fine](../../spikes/s1-scallop/results/sphere/f-fine.json) | 0.1225 | 0.1837 | 1 | 1.7502 | 456967 | 79.8 | 351.6 |
| sphere | [f-fine-order2](../../spikes/s1-scallop/results/sphere/f-fine-order2.json) | 0.1225 | 0.1837 | 2 | 0.4740 | 456967 | 88.6 | 357.1 |
| sphere | [f-fine-fixed-width-order2](../../spikes/s1-scallop/results/sphere/f-fine-fixed-width-order2.json) | 0.1225 | 0.3674 | 2 | 0.1354 | 921114 | 172.3 | 967.4 |
| sphere | [f-thin-band](../../spikes/s1-scallop/results/sphere/f-thin-band.json) | 0.2449 | 0.2205 | 1 | 3.9889 | 68209 | 35.4 | 112.1 |
| sphere | [f-wide-band](../../spikes/s1-scallop/results/sphere/f-wide-band.json) | 0.2449 | 0.6124 | 1 | 0.6939 | 194713 | 55.0 | 352.1 |
| sphere | [f-wide-band-order2](../../spikes/s1-scallop/results/sphere/f-wide-band-order2.json) | 0.2449 | 0.6124 | 2 | 0.1461 | 194713 | 52.5 | 356.8 |
| ramp | [f](../../spikes/s1-scallop/results/ramp/f.json) | 0.2449 | 0.3674 | 1 | 3.3494 | 216594 | 78.2 | 159.9 |
| ramp | [f2](../../spikes/s1-scallop/results/ramp/f2.json) | 0.2449 | 0.3674 | 2 | 0.2929 | 216594 | 76.6 | 160.9 |
| ramp | [f-coarse](../../spikes/s1-scallop/results/ramp/f-coarse.json) | 0.4899 | 0.7348 | 1 | 3.2532 | 55164 | 17.0 | 61.2 |
| ramp | [f-coarse-order2](../../spikes/s1-scallop/results/ramp/f-coarse-order2.json) | 0.4899 | 0.7348 | 2 | 0.2699 | 55164 | 17.0 | 61.0 |
| ramp | [f-fine](../../spikes/s1-scallop/results/ramp/f-fine.json) | 0.1225 | 0.1837 | 1 | 3.3928 | 856790 | 124.7 | 309.1 |
| ramp | [f-fine-order2](../../spikes/s1-scallop/results/ramp/f-fine-order2.json) | 0.1225 | 0.1837 | 2 | 0.4049 | 856790 | 125.3 | 308.9 |
| ramp | [f-fine-fixed-width-order2](../../spikes/s1-scallop/results/ramp/f-fine-fixed-width-order2.json) | 0.1225 | 0.3674 | 2 | 0.5062 | 1754559 | 200.7 | 862.6 |
| ramp | [f-thin-band](../../spikes/s1-scallop/results/ramp/f-thin-band.json) | 0.2449 | 0.2205 | 1 | 7.8132 | 116800 | 26.5 | 61.8 |
| ramp | [f-wide-band](../../spikes/s1-scallop/results/ramp/f-wide-band.json) | 0.2449 | 0.6124 | 1 | 1.7399 | 347086 | 64.0 | 227.7 |
| ramp | [f-wide-band-order2](../../spikes/s1-scallop/results/ramp/f-wide-band-order2.json) | 0.2449 | 0.6124 | 2 | 0.6664 | 347086 | 63.6 | 229.4 |
| fin | [f](../../spikes/s1-scallop/results/fin/f.json) | 0.2000 | 0.7000 | 1 | 22.7864 | 30372 | 10.3 | 21.6 |
| fin | [mesh](../../spikes/s1-scallop/results/fin/mesh.json) | — | — | — | 0.0000 | — | 5.1 | 1.7 |
| fin | [f-coarse](../../spikes/s1-scallop/results/fin/f-coarse.json) | 0.4899 | 0.7348 | 1 | 22.7278 | 2019 | 3.9 | 2.6 |
| fin | [f-coarse-order2](../../spikes/s1-scallop/results/fin/f-coarse-order2.json) | 0.4899 | 0.7348 | 2 | 23.0563 | 2019 | 4.1 | 2.7 |
| fin | [f-fine](../../spikes/s1-scallop/results/fin/f-fine.json) | 0.1225 | 0.1837 | 1 | 0.5019 | 32280 | 7.8 | 10.2 |
| fin | [f-fine-order2](../../spikes/s1-scallop/results/fin/f-fine-order2.json) | 0.1225 | 0.1837 | 2 | 0.6245 | 32280 | 7.8 | 10.4 |
| fin | [f-fine-fixed-width-order2](../../spikes/s1-scallop/results/fin/f-fine-fixed-width-order2.json) | 0.1225 | 0.3674 | 2 | 1.3548 | 66456 | 15.2 | 27.3 |
| fin | [f-thin-band](../../spikes/s1-scallop/results/fin/f-thin-band.json) | 0.2449 | 0.2205 | 1 | 0.0152 | 2678 | 4.0 | 2.0 |
| fin | [f-wide-band](../../spikes/s1-scallop/results/fin/f-wide-band.json) | 0.2449 | 0.6124 | 1 | 22.7760 | 13718 | 5.2 | 9.2 |
| fin | [f-wide-band-order2](../../spikes/s1-scallop/results/fin/f-wide-band-order2.json) | 0.2449 | 0.6124 | 2 | 22.9859 | 13718 | 5.4 | 9.4 |
| mold | [f](../../spikes/s1-scallop/results/mold/f.json) | 0.2449 | 0.3674 | 1 | — | 41111 | 51.0 | 370.4 |
| mold | [f2](../../spikes/s1-scallop/results/mold/f2.json) | 0.2449 | 0.3674 | 2 | — | 41111 | 51.0 | 369.5 |
| mold | [f-coarse](../../spikes/s1-scallop/results/mold/f-coarse.json) | 0.4899 | 0.7348 | 1 | — | 10571 | 55.5 | 281.7 |
| mold | [f-coarse-order2](../../spikes/s1-scallop/results/mold/f-coarse-order2.json) | 0.4899 | 0.7348 | 2 | — | 10571 | 55.2 | 280.9 |
| mold | [f-fine](../../spikes/s1-scallop/results/mold/f-fine.json) | 0.1225 | 0.1837 | 1 | — | 159181 | 71.5 | 369.8 |
| mold | [f-fine-order2](../../spikes/s1-scallop/results/mold/f-fine-order2.json) | 0.1225 | 0.1837 | 2 | — | 159181 | 69.2 | 370.7 |
| mold | [f-fine-fixed-width-order2](../../spikes/s1-scallop/results/mold/f-fine-fixed-width-order2.json) | 0.1225 | 0.3674 | 2 | — | 327003 | 96.2 | 688.6 |
| mold | [f-thin-band](../../spikes/s1-scallop/results/mold/f-thin-band.json) | 0.2449 | 0.2205 | 1 | — | 24348 | 56.6 | 266.8 |
| mold | [f-wide-band](../../spikes/s1-scallop/results/mold/f-wide-band.json) | 0.2449 | 0.6124 | 1 | — | 70822 | 59.0 | 418.2 |
| mold | [f-wide-band-order2](../../spikes/s1-scallop/results/mold/f-wide-band-order2.json) | 0.2449 | 0.6124 | 2 | — | 70822 | 63.4 | 418.9 |
| mold | [work-f](../../spikes/s1-scallop/results/mold/work-f.json) | 0.2449 | 0.3674 | 1 | — | 41111 | 123.0 | 637.7 |
| mold | [work-f2](../../spikes/s1-scallop/results/mold/work-f2.json) | 0.2449 | 0.3674 | 2 | — | 41111 | 117.5 | 634.2 |
| mold | [work-bridged-f](../../spikes/s1-scallop/results/mold/work-bridged-f.json) | 0.2449 | 0.3674 | 1 | — | 41111 | 117.8 | 680.8 |
| mold | [work-bridged-f2](../../spikes/s1-scallop/results/mold/work-bridged-f2.json) | 0.2449 | 0.3674 | 2 | — | 41111 | 118.2 | 687.4 |

### Tilted bull on the ramp

Both variants replay the bull with the same fixed tool axis and differ in how the weighted field estimates cross-feed spacing. Crest is the area-weighted percentage within ±20% of the 5 µm target on measured interior crests. Residual p95 is measured over the interior area.

| Solver | Normal section crest (%) | Normal section residual p95 (µm) | Swept envelope crest (%) | Swept envelope residual p95 (µm) |
| --- | ---: | ---: | ---: | ---: |
| h0 | [0.1](../../spikes/s1-scallop/results/ramp-tilted/h0.json) | 2.81 | [98.7](../../spikes/s1-scallop/results/ramp-tilted/h0-envelope.json) | 4.54 |
| h1 | [0.0](../../spikes/s1-scallop/results/ramp-tilted/h1.json) | 2.84 | [98.7](../../spikes/s1-scallop/results/ramp-tilted/h1-envelope.json) | 4.53 |
| h2 | [3.0](../../spikes/s1-scallop/results/ramp-tilted/h2.json) | 2.84 | [98.5](../../spikes/s1-scallop/results/ramp-tilted/h2-envelope.json) | 4.58 |
| f | [0.0](../../spikes/s1-scallop/results/ramp-tilted/f.json) | 2.24 | [65.1](../../spikes/s1-scallop/results/ramp-tilted/f-envelope.json) | 4.28 |
| f2 | [0.0](../../spikes/s1-scallop/results/ramp-tilted/f2.json) | 2.58 | [98.0](../../spikes/s1-scallop/results/ramp-tilted/f2-envelope.json) | 4.41 |
| mesh | [0.5](../../spikes/s1-scallop/results/ramp-tilted/mesh.json) | 2.83 | [96.4](../../spikes/s1-scallop/results/ramp-tilted/mesh-envelope.json) | 4.61 |

### Uniform spacing, weighted spacing and parallel replay

Crest compliance uses the scanline ridge where available and spacing-scale patch maxima otherwise. The raw pointwise fraction and residual p95 are area-based. Parallel uses a fixed XY stepover on the sphere and ramp. The closed lobe has no XY raster control.

| Case | Solver | Uniform crest (%) | Weighted crest (%) | Uniform pointwise (%) | Weighted pointwise (%) | Uniform residual p95 (µm) | Weighted residual p95 (µm) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| sphere | [h0](../../spikes/s1-scallop/results/sphere/h0.json) | 96.7 | 97.0 | 14.7 | 10.3 | 10.02 | 9.08 |
| sphere | [h1](../../spikes/s1-scallop/results/sphere/h1.json) | 96.6 | 97.0 | 15.3 | 11.2 | 10.05 | 9.15 |
| sphere | [h2](../../spikes/s1-scallop/results/sphere/h2.json) | 96.6 | 96.9 | 14.9 | 9.7 | 9.99 | 9.09 |
| sphere | [f](../../spikes/s1-scallop/results/sphere/f.json) | 95.4 | 51.1 | 8.0 | 3.3 | 8.51 | 7.71 |
| sphere | [f2](../../spikes/s1-scallop/results/sphere/f2.json) | 96.5 | 96.8 | 13.1 | 8.8 | 9.55 | 8.67 |
| sphere | [mesh](../../spikes/s1-scallop/results/sphere/mesh.json) | 96.5 | 97.1 | 13.2 | 9.6 | 10.31 | 9.09 |
| sphere | [parallel](../../spikes/s1-scallop/results/sphere/parallel.json) | 77.5 | — | 12.4 | — | 10.83 | — |
| ramp | [h0](../../spikes/s1-scallop/results/ramp/h0.json) | 86.8 | 99.0 | 10.8 | 11.4 | 8.89 | 9.29 |
| ramp | [h1](../../spikes/s1-scallop/results/ramp/h1.json) | 86.9 | 98.6 | 10.1 | 10.6 | 9.37 | 9.10 |
| ramp | [h2](../../spikes/s1-scallop/results/ramp/h2.json) | 87.0 | 98.5 | 10.5 | 10.6 | 9.22 | 9.11 |
| ramp | [f](../../spikes/s1-scallop/results/ramp/f.json) | 76.6 | 81.3 | 7.4 | 7.2 | 9.31 | 8.81 |
| ramp | [f2](../../spikes/s1-scallop/results/ramp/f2.json) | 88.5 | 98.8 | 10.6 | 10.7 | 9.18 | 8.96 |
| ramp | [mesh](../../spikes/s1-scallop/results/ramp/mesh.json) | 86.8 | 97.9 | 11.0 | 10.0 | 9.07 | 9.49 |
| ramp | [parallel](../../spikes/s1-scallop/results/ramp/parallel.json) | 61.3 | — | 12.1 | — | 14.64 | — |
| lobe | [h0](../../spikes/s1-scallop/results/lobe/h0.json) | 62.3 | 66.2 | 15.9 | 15.6 | 10.90 | 10.76 |
| lobe | [h1](../../spikes/s1-scallop/results/lobe/h1.json) | 95.4 | 95.4 | 10.9 | 10.9 | 9.11 | 9.11 |
| lobe | [h2](../../spikes/s1-scallop/results/lobe/h2.json) | 96.0 | 95.9 | 11.2 | 11.1 | 9.18 | 9.18 |
| lobe | [f](../../spikes/s1-scallop/results/lobe/f.json) | 95.1 | 95.1 | 11.0 | 11.0 | 8.95 | 8.95 |
| lobe | [f2](../../spikes/s1-scallop/results/lobe/f2.json) | 95.3 | 95.3 | 11.3 | 11.3 | 9.15 | 9.15 |
| lobe | [mesh](../../spikes/s1-scallop/results/lobe/mesh.json) | 95.1 | 95.1 | 11.0 | 11.0 | 8.95 | 8.95 |

### Analytic distance and contour convergence

Errors are p95 absolute distance and within-level analytic jitter in mm. The level offset is the p95 absolute offset of a level's median analytic distance from its requested value, reported at 4×. Empirical orders use the corresponding error ratio log₂(Ecoarse/Efine) at each doubling of nominal resolution. Mesh marching has no diffusion time. The good sphere uses concentric rings with circumferential resolution scaled to the ring radius. The good ramp and lobe controls use structured meshes.

| Case | Tessellation | Solver | m | Distance p95 1× / 2× / 4× (mm) | Distance order 1→2 / 2→4 | Jitter p95 1× / 2× / 4× (mm) | Jitter order 1→2 / 2→4 | Level offset p95 4× (mm) |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| sphere | Good | h0 | 1 | [0.0071](../../spikes/s1-scallop/results/sphere/h0-resolution-1x.json) / [0.0022](../../spikes/s1-scallop/results/sphere/h0-resolution-2x.json) / [0.0007](../../spikes/s1-scallop/results/sphere/h0-resolution-4x.json) | 1.70 / 1.58 | [0.0080](../../spikes/s1-scallop/results/sphere/h0-resolution-1x.json) / [0.0026](../../spikes/s1-scallop/results/sphere/h0-resolution-2x.json) / [0.0009](../../spikes/s1-scallop/results/sphere/h0-resolution-4x.json) | 1.61 / 1.55 | 0.0001 |
| sphere | Good | h2 | 1 | [0.0073](../../spikes/s1-scallop/results/sphere/h2-resolution-1x.json) / [0.0022](../../spikes/s1-scallop/results/sphere/h2-resolution-2x.json) / [0.0007](../../spikes/s1-scallop/results/sphere/h2-resolution-4x.json) | 1.76 / 1.54 | [0.0080](../../spikes/s1-scallop/results/sphere/h2-resolution-1x.json) / [0.0027](../../spikes/s1-scallop/results/sphere/h2-resolution-2x.json) / [0.0009](../../spikes/s1-scallop/results/sphere/h2-resolution-4x.json) | 1.59 / 1.56 | 0.0001 |
| sphere | Good | mesh | — | [0.0795](../../spikes/s1-scallop/results/sphere/mesh-resolution-1x.json) / [0.0398](../../spikes/s1-scallop/results/sphere/mesh-resolution-2x.json) / [0.0202](../../spikes/s1-scallop/results/sphere/mesh-resolution-4x.json) | 1.00 / 0.98 | [0.0259](../../spikes/s1-scallop/results/sphere/mesh-resolution-1x.json) / [0.0138](../../spikes/s1-scallop/results/sphere/mesh-resolution-2x.json) / [0.0071](../../spikes/s1-scallop/results/sphere/mesh-resolution-4x.json) | 0.91 / 0.96 | 0.0224 |
| sphere-apex | Good | h0 | 1 | [0.0487](../../spikes/s1-scallop/results/sphere-apex/h0-resolution-1x.json) / [0.0241](../../spikes/s1-scallop/results/sphere-apex/h0-resolution-2x.json) / [0.0124](../../spikes/s1-scallop/results/sphere-apex/h0-resolution-4x.json) | 1.01 / 0.96 | [0.0044](../../spikes/s1-scallop/results/sphere-apex/h0-resolution-1x.json) / [0.0022](../../spikes/s1-scallop/results/sphere-apex/h0-resolution-2x.json) / [0.0015](../../spikes/s1-scallop/results/sphere-apex/h0-resolution-4x.json) | 0.99 / 0.56 | 0.0108 |
| sphere-apex | Good | h2 | 1 | [0.0478](../../spikes/s1-scallop/results/sphere-apex/h2-resolution-1x.json) / [0.0239](../../spikes/s1-scallop/results/sphere-apex/h2-resolution-2x.json) / [0.0123](../../spikes/s1-scallop/results/sphere-apex/h2-resolution-4x.json) | 1.00 / 0.96 | [0.0050](../../spikes/s1-scallop/results/sphere-apex/h2-resolution-1x.json) / [0.0028](../../spikes/s1-scallop/results/sphere-apex/h2-resolution-2x.json) / [0.0018](../../spikes/s1-scallop/results/sphere-apex/h2-resolution-4x.json) | 0.85 / 0.63 | 0.0104 |
| sphere-apex | Good | mesh | — | [0.2149](../../spikes/s1-scallop/results/sphere-apex/mesh-resolution-1x.json) / [0.1309](../../spikes/s1-scallop/results/sphere-apex/mesh-resolution-2x.json) / [0.0775](../../spikes/s1-scallop/results/sphere-apex/mesh-resolution-4x.json) | 0.72 / 0.76 | [0.1537](../../spikes/s1-scallop/results/sphere-apex/mesh-resolution-1x.json) / [0.0930](../../spikes/s1-scallop/results/sphere-apex/mesh-resolution-2x.json) / [0.0549](../../spikes/s1-scallop/results/sphere-apex/mesh-resolution-4x.json) | 0.72 / 0.76 | 0.0702 |
| ramp-point | Good | h0 | 1 | [0.5040](../../spikes/s1-scallop/results/ramp-point/h0-resolution-1x.json) / [0.4997](../../spikes/s1-scallop/results/ramp-point/h0-resolution-2x.json) / [0.5291](../../spikes/s1-scallop/results/ramp-point/h0-resolution-4x.json) | 0.01 / -0.08 | [0.3613](../../spikes/s1-scallop/results/ramp-point/h0-resolution-1x.json) / [0.2858](../../spikes/s1-scallop/results/ramp-point/h0-resolution-2x.json) / [0.2589](../../spikes/s1-scallop/results/ramp-point/h0-resolution-4x.json) | 0.34 / 0.14 | 0.4837 |
| ramp-point | Good | h2 | 1 | [0.5040](../../spikes/s1-scallop/results/ramp-point/h2-resolution-1x.json) / [0.4997](../../spikes/s1-scallop/results/ramp-point/h2-resolution-2x.json) / [0.5291](../../spikes/s1-scallop/results/ramp-point/h2-resolution-4x.json) | 0.01 / -0.08 | [0.3613](../../spikes/s1-scallop/results/ramp-point/h2-resolution-1x.json) / [0.2858](../../spikes/s1-scallop/results/ramp-point/h2-resolution-2x.json) / [0.2589](../../spikes/s1-scallop/results/ramp-point/h2-resolution-4x.json) | 0.34 / 0.14 | 0.4837 |
| ramp-point | Good | mesh | — | [0.3438](../../spikes/s1-scallop/results/ramp-point/mesh-resolution-1x.json) / [0.2080](../../spikes/s1-scallop/results/ramp-point/mesh-resolution-2x.json) / [0.1094](../../spikes/s1-scallop/results/ramp-point/mesh-resolution-4x.json) | 0.73 / 0.93 | [0.2074](../../spikes/s1-scallop/results/ramp-point/mesh-resolution-1x.json) / [0.1135](../../spikes/s1-scallop/results/ramp-point/mesh-resolution-2x.json) / [0.0630](../../spikes/s1-scallop/results/ramp-point/mesh-resolution-4x.json) | 0.87 / 0.85 | 0.0891 |
| lobe-point | Good | h0 | 1 | [0.3928](../../spikes/s1-scallop/results/lobe-point/h0-resolution-1x.json) / [0.2531](../../spikes/s1-scallop/results/lobe-point/h0-resolution-2x.json) / [0.1838](../../spikes/s1-scallop/results/lobe-point/h0-resolution-4x.json) | 0.63 / 0.46 | [0.2127](../../spikes/s1-scallop/results/lobe-point/h0-resolution-1x.json) / [0.1512](../../spikes/s1-scallop/results/lobe-point/h0-resolution-2x.json) / [0.1216](../../spikes/s1-scallop/results/lobe-point/h0-resolution-4x.json) | 0.49 / 0.31 | 0.1404 |
| lobe-point | Good | h2 | 1 | [0.3928](../../spikes/s1-scallop/results/lobe-point/h2-resolution-1x.json) / [0.2531](../../spikes/s1-scallop/results/lobe-point/h2-resolution-2x.json) / [0.1838](../../spikes/s1-scallop/results/lobe-point/h2-resolution-4x.json) | 0.63 / 0.46 | [0.2127](../../spikes/s1-scallop/results/lobe-point/h2-resolution-1x.json) / [0.1512](../../spikes/s1-scallop/results/lobe-point/h2-resolution-2x.json) / [0.1216](../../spikes/s1-scallop/results/lobe-point/h2-resolution-4x.json) | 0.49 / 0.31 | 0.1404 |
| lobe-point | Good | mesh | — | [0.2762](../../spikes/s1-scallop/results/lobe-point/mesh-resolution-1x.json) / [0.1973](../../spikes/s1-scallop/results/lobe-point/mesh-resolution-2x.json) / [0.0860](../../spikes/s1-scallop/results/lobe-point/mesh-resolution-4x.json) | 0.49 / 1.20 | [0.1263](../../spikes/s1-scallop/results/lobe-point/mesh-resolution-1x.json) / [0.0934](../../spikes/s1-scallop/results/lobe-point/mesh-resolution-2x.json) / [0.0435](../../spikes/s1-scallop/results/lobe-point/mesh-resolution-4x.json) | 0.44 / 1.10 | 0.0655 |
| ramp-point | Unstructured | h0 | 1 | [0.3189](../../spikes/s1-scallop/results/ramp-point/h0-unstructured-1x-m1.json) / [0.3249](../../spikes/s1-scallop/results/ramp-point/h0-unstructured-2x-m1.json) / [0.3444](../../spikes/s1-scallop/results/ramp-point/h0-unstructured-4x-m1.json) | -0.03 / -0.08 | [0.2019](../../spikes/s1-scallop/results/ramp-point/h0-unstructured-1x-m1.json) / [0.1191](../../spikes/s1-scallop/results/ramp-point/h0-unstructured-2x-m1.json) / [0.0926](../../spikes/s1-scallop/results/ramp-point/h0-unstructured-4x-m1.json) | 0.76 / 0.36 | 0.3302 |
| ramp-point | Unstructured | h0 | 4 | [0.6443](../../spikes/s1-scallop/results/ramp-point/h0-unstructured-1x-m4.json) / [0.2889](../../spikes/s1-scallop/results/ramp-point/h0-unstructured-2x-m4.json) / [0.1302](../../spikes/s1-scallop/results/ramp-point/h0-unstructured-4x-m4.json) | 1.16 / 1.15 | [0.4426](../../spikes/s1-scallop/results/ramp-point/h0-unstructured-1x-m4.json) / [0.2066](../../spikes/s1-scallop/results/ramp-point/h0-unstructured-2x-m4.json) / [0.1031](../../spikes/s1-scallop/results/ramp-point/h0-unstructured-4x-m4.json) | 1.10 / 1.00 | 0.0558 |
| ramp-point | Unstructured | h0 | 16 | [1.4872](../../spikes/s1-scallop/results/ramp-point/h0-unstructured-1x-m16.json) / [0.7176](../../spikes/s1-scallop/results/ramp-point/h0-unstructured-2x-m16.json) / [0.3693](../../spikes/s1-scallop/results/ramp-point/h0-unstructured-4x-m16.json) | 1.05 / 0.96 | [0.9495](../../spikes/s1-scallop/results/ramp-point/h0-unstructured-1x-m16.json) / [0.4418](../../spikes/s1-scallop/results/ramp-point/h0-unstructured-2x-m16.json) / [0.2088](../../spikes/s1-scallop/results/ramp-point/h0-unstructured-4x-m16.json) | 1.10 / 1.08 | 0.2962 |
| ramp-point | Unstructured | h2 | 1 | [0.3290](../../spikes/s1-scallop/results/ramp-point/h2-unstructured-1x-m1.json) / [0.3249](../../spikes/s1-scallop/results/ramp-point/h2-unstructured-2x-m1.json) / [0.3444](../../spikes/s1-scallop/results/ramp-point/h2-unstructured-4x-m1.json) | 0.02 / -0.08 | [0.2109](../../spikes/s1-scallop/results/ramp-point/h2-unstructured-1x-m1.json) / [0.1191](../../spikes/s1-scallop/results/ramp-point/h2-unstructured-2x-m1.json) / [0.0926](../../spikes/s1-scallop/results/ramp-point/h2-unstructured-4x-m1.json) | 0.82 / 0.36 | 0.3302 |
| ramp-point | Unstructured | h2 | 4 | [0.6436](../../spikes/s1-scallop/results/ramp-point/h2-unstructured-1x-m4.json) / [0.2889](../../spikes/s1-scallop/results/ramp-point/h2-unstructured-2x-m4.json) / [0.1302](../../spikes/s1-scallop/results/ramp-point/h2-unstructured-4x-m4.json) | 1.16 / 1.15 | [0.4438](../../spikes/s1-scallop/results/ramp-point/h2-unstructured-1x-m4.json) / [0.2066](../../spikes/s1-scallop/results/ramp-point/h2-unstructured-2x-m4.json) / [0.1031](../../spikes/s1-scallop/results/ramp-point/h2-unstructured-4x-m4.json) | 1.10 / 1.00 | 0.0559 |
| ramp-point | Unstructured | h2 | 16 | [1.4857](../../spikes/s1-scallop/results/ramp-point/h2-unstructured-1x-m16.json) / [0.7176](../../spikes/s1-scallop/results/ramp-point/h2-unstructured-2x-m16.json) / [0.3693](../../spikes/s1-scallop/results/ramp-point/h2-unstructured-4x-m16.json) | 1.05 / 0.96 | [0.9496](../../spikes/s1-scallop/results/ramp-point/h2-unstructured-1x-m16.json) / [0.4418](../../spikes/s1-scallop/results/ramp-point/h2-unstructured-2x-m16.json) / [0.2088](../../spikes/s1-scallop/results/ramp-point/h2-unstructured-4x-m16.json) | 1.10 / 1.08 | 0.2962 |
| ramp-point | Unstructured | mesh | — | [0.3546](../../spikes/s1-scallop/results/ramp-point/mesh-unstructured-1x.json) / [0.2092](../../spikes/s1-scallop/results/ramp-point/mesh-unstructured-2x.json) / [0.1126](../../spikes/s1-scallop/results/ramp-point/mesh-unstructured-4x.json) | 0.76 / 0.89 | [0.1174](../../spikes/s1-scallop/results/ramp-point/mesh-unstructured-1x.json) / [0.0802](../../spikes/s1-scallop/results/ramp-point/mesh-unstructured-2x.json) / [0.0406](../../spikes/s1-scallop/results/ramp-point/mesh-unstructured-4x.json) | 0.55 / 0.98 | 0.0994 |
| lobe-point | Unstructured | h0 | 1 | [0.3368](../../spikes/s1-scallop/results/lobe-point/h0-unstructured-1x-m1.json) / [0.2003](../../spikes/s1-scallop/results/lobe-point/h0-unstructured-2x-m1.json) / [0.1337](../../spikes/s1-scallop/results/lobe-point/h0-unstructured-4x-m1.json) | 0.75 / 0.58 | [0.1767](../../spikes/s1-scallop/results/lobe-point/h0-unstructured-1x-m1.json) / [0.1012](../../spikes/s1-scallop/results/lobe-point/h0-unstructured-2x-m1.json) / [0.0667](../../spikes/s1-scallop/results/lobe-point/h0-unstructured-4x-m1.json) | 0.80 / 0.60 | 0.0781 |
| lobe-point | Unstructured | h0 | 4 | [0.4679](../../spikes/s1-scallop/results/lobe-point/h0-unstructured-1x-m4.json) / [0.2304](../../spikes/s1-scallop/results/lobe-point/h0-unstructured-2x-m4.json) / [0.1122](../../spikes/s1-scallop/results/lobe-point/h0-unstructured-4x-m4.json) | 1.02 / 1.04 | [0.3307](../../spikes/s1-scallop/results/lobe-point/h0-unstructured-1x-m4.json) / [0.1510](../../spikes/s1-scallop/results/lobe-point/h0-unstructured-2x-m4.json) / [0.0723](../../spikes/s1-scallop/results/lobe-point/h0-unstructured-4x-m4.json) | 1.13 / 1.06 | 0.0657 |
| lobe-point | Unstructured | h0 | 16 | [0.9596](../../spikes/s1-scallop/results/lobe-point/h0-unstructured-1x-m16.json) / [0.5051](../../spikes/s1-scallop/results/lobe-point/h0-unstructured-2x-m16.json) / [0.2609](../../spikes/s1-scallop/results/lobe-point/h0-unstructured-4x-m16.json) | 0.93 / 0.95 | [0.7365](../../spikes/s1-scallop/results/lobe-point/h0-unstructured-1x-m16.json) / [0.3238](../../spikes/s1-scallop/results/lobe-point/h0-unstructured-2x-m16.json) / [0.1436](../../spikes/s1-scallop/results/lobe-point/h0-unstructured-4x-m16.json) | 1.19 / 1.17 | 0.2003 |
| lobe-point | Unstructured | h2 | 1 | [0.3370](../../spikes/s1-scallop/results/lobe-point/h2-unstructured-1x-m1.json) / [0.2003](../../spikes/s1-scallop/results/lobe-point/h2-unstructured-2x-m1.json) / [0.1337](../../spikes/s1-scallop/results/lobe-point/h2-unstructured-4x-m1.json) | 0.75 / 0.58 | [0.1768](../../spikes/s1-scallop/results/lobe-point/h2-unstructured-1x-m1.json) / [0.1012](../../spikes/s1-scallop/results/lobe-point/h2-unstructured-2x-m1.json) / [0.0667](../../spikes/s1-scallop/results/lobe-point/h2-unstructured-4x-m1.json) | 0.80 / 0.60 | 0.0781 |
| lobe-point | Unstructured | h2 | 4 | [0.4680](../../spikes/s1-scallop/results/lobe-point/h2-unstructured-1x-m4.json) / [0.2304](../../spikes/s1-scallop/results/lobe-point/h2-unstructured-2x-m4.json) / [0.1122](../../spikes/s1-scallop/results/lobe-point/h2-unstructured-4x-m4.json) | 1.02 / 1.04 | [0.3307](../../spikes/s1-scallop/results/lobe-point/h2-unstructured-1x-m4.json) / [0.1510](../../spikes/s1-scallop/results/lobe-point/h2-unstructured-2x-m4.json) / [0.0723](../../spikes/s1-scallop/results/lobe-point/h2-unstructured-4x-m4.json) | 1.13 / 1.06 | 0.0657 |
| lobe-point | Unstructured | h2 | 16 | [0.9604](../../spikes/s1-scallop/results/lobe-point/h2-unstructured-1x-m16.json) / [0.5051](../../spikes/s1-scallop/results/lobe-point/h2-unstructured-2x-m16.json) / [0.2609](../../spikes/s1-scallop/results/lobe-point/h2-unstructured-4x-m16.json) | 0.93 / 0.95 | [0.7366](../../spikes/s1-scallop/results/lobe-point/h2-unstructured-1x-m16.json) / [0.3238](../../spikes/s1-scallop/results/lobe-point/h2-unstructured-2x-m16.json) / [0.1436](../../spikes/s1-scallop/results/lobe-point/h2-unstructured-4x-m16.json) | 1.19 / 1.17 | 0.2003 |
| lobe-point | Unstructured | mesh | — | [0.3356](../../spikes/s1-scallop/results/lobe-point/mesh-unstructured-1x.json) / [0.2080](../../spikes/s1-scallop/results/lobe-point/mesh-unstructured-2x.json) / [0.1124](../../spikes/s1-scallop/results/lobe-point/mesh-unstructured-4x.json) | 0.69 / 0.89 | [0.1089](../../spikes/s1-scallop/results/lobe-point/mesh-unstructured-1x.json) / [0.0824](../../spikes/s1-scallop/results/lobe-point/mesh-unstructured-2x.json) / [0.0462](../../spikes/s1-scallop/results/lobe-point/mesh-unstructured-4x.json) | 0.40 / 0.83 | 0.1039 |

### H1 diffusion time on the good sphere

Both rows use the same H1 target remesh edge and working-mesh resolutions. Common time measures h on the working mesh to compare H0/H1/H2 at equal physical diffusion time. Native time measures h on the remesh to compare H1 across working resolutions while maintaining diffusion at its discretization scale.

| H1 time basis | Actual t 1× / 2× / 4× (mm²) | Distance p95 1× / 2× / 4× (mm) | Distance order 1→2 / 2→4 | Jitter p95 1× / 2× / 4× (mm) | Jitter order 1→2 / 2→4 | Level offset p95 4× (mm) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Common | 0.4377 / 0.1099 / 0.0275 | [0.0723](../../spikes/s1-scallop/results/sphere/h1-resolution-1x.json) / [0.2287](../../spikes/s1-scallop/results/sphere/h1-resolution-2x.json) / [0.5979](../../spikes/s1-scallop/results/sphere/h1-resolution-4x.json) | -1.66 / -1.39 | [0.0106](../../spikes/s1-scallop/results/sphere/h1-resolution-1x.json) / [0.1439](../../spikes/s1-scallop/results/sphere/h1-resolution-2x.json) / [0.2241](../../spikes/s1-scallop/results/sphere/h1-resolution-4x.json) | -3.76 / -0.64 | 0.5694 |
| Native | 0.2421 / 0.2530 / 0.2403 | [0.1240](../../spikes/s1-scallop/results/sphere/h1-local-resolution-1x.json) / [0.0995](../../spikes/s1-scallop/results/sphere/h1-local-resolution-2x.json) / [0.0969](../../spikes/s1-scallop/results/sphere/h1-local-resolution-4x.json) | 0.32 / 0.04 | [0.0172](../../spikes/s1-scallop/results/sphere/h1-local-resolution-1x.json) / [0.0690](../../spikes/s1-scallop/results/sphere/h1-local-resolution-2x.json) / [0.0415](../../spikes/s1-scallop/results/sphere/h1-local-resolution-4x.json) | -2.00 / 0.73 | 0.0902 |

## Failure catalogue

The figures show the primary field and guides, or the solver error. Numeric
entries are absolute distance p95 in mm against the fixture truth. A silent
failure returns a finite field or guides despite a topology or accuracy
problem. A detectable failure returns an error or has a direct geometry
counter. The F column uses first-order marching except where indicated.

| Fixture | H0 | H1 | H2 | Mesh marching | Narrow band F | WP-27 check |
|---|---|---|---|---|---|---|
| Slivers | [0.0360, silent bias](../../spikes/s1-scallop/results/sliver/h0.svg) | [0.0331, silent bias](../../spikes/s1-scallop/results/sliver/h1.svg) | [0.0358, silent bias](../../spikes/s1-scallop/results/sliver/h2.svg) | [<0.0001, finite](../../spikes/s1-scallop/results/sliver/mesh.svg) | [<0.0001, finite](../../spikes/s1-scallop/results/sliver/f.svg) | Detect the 25 triangles below 1° in prep. Check support and test oblique fronts separately. This fixture is aligned. |
| Opened seam (0.004 mm) | [Detectable, one unseeded component](../../spikes/s1-scallop/results/seam/h0.svg) | [Detectable, one unseeded component](../../spikes/s1-scallop/results/seam/h1.svg) | [Detectable, one unseeded component](../../spikes/s1-scallop/results/seam/h2.svg) | [Detectable, 169/338 vertices unreached](../../spikes/s1-scallop/results/seam/mesh.svg) | [Silent crossing, <0.0001 against the continuous coordinate](../../spikes/s1-scallop/results/seam/f.svg) | Classify seams using CAD provenance. Compare seed reachability on the working mesh before solving. |
| Zero-area facet | [Finite after prep](../../spikes/s1-scallop/results/degenerate/h0.svg) | [Finite after prep](../../spikes/s1-scallop/results/degenerate/h1.svg) | [Finite after prep](../../spikes/s1-scallop/results/degenerate/h2.svg) | [Finite after prep](../../spikes/s1-scallop/results/degenerate/mesh.svg) | [Finite after prep](../../spikes/s1-scallop/results/degenerate/f.svg) | Prep detects and removes the one zero-area facet. Verify resulting incidence and field support. |
| Nonmanifold edge | [Silent, 36 open pieces](../../spikes/s1-scallop/results/nonmanifold/h0.svg) | [Silent, 36 open pieces](../../spikes/s1-scallop/results/nonmanifold/h1.svg) | [Detectable, rejects 12 edges](../../spikes/s1-scallop/results/nonmanifold/h2.svg) | [Silent, 36 open pieces](../../spikes/s1-scallop/results/nonmanifold/mesh.svg) | [Silent, 35 open pieces](../../spikes/s1-scallop/results/nonmanifold/f.svg) | Reject ambiguous incidence or split explicitly authorized sheets. Check edge uses and vertex links before marching. The open-piece counts show completion on an ambiguous junction. |
| Sharp crease | [0.0439, finite](../../spikes/s1-scallop/results/crease/h0.svg) | [0.0444, finite](../../spikes/s1-scallop/results/crease/h1.svg) | [0.0439, finite](../../spikes/s1-scallop/results/crease/h2.svg) | [<0.0001, finite](../../spikes/s1-scallop/results/crease/mesh.svg) | [0.2186, silent drift](../../spikes/s1-scallop/results/crease/f.svg) | Check dihedral angles and mark traversal policy. Check cutter contact, axis continuity and clearance separately even for an accurate field. |
| 1 mm fin | [0.0631, finite](../../spikes/s1-scallop/results/fin/h0.svg) | [0.1159, finite](../../spikes/s1-scallop/results/fin/h1.svg) | [0.0631, finite](../../spikes/s1-scallop/results/fin/h2.svg) | [<0.0001, follows the fold](../../spikes/s1-scallop/results/fin/mesh.svg) | [22.7864, silent short circuit](../../spikes/s1-scallop/results/fin/f.svg) | Compare front reachability across facing sheets. Require separate band labels or use surface connectivity. |
| Hole / island | [0.4095, silent distance error](../../spikes/s1-scallop/results/hole/h0.svg) | [0.3819, silent distance error](../../spikes/s1-scallop/results/hole/h1.svg) | [0.4095, silent distance error](../../spikes/s1-scallop/results/hole/h2.svg) | [0.0656, finite](../../spikes/s1-scallop/results/hole/mesh.svg) | [0.0506, finite with 0.4069 max](../../spikes/s1-scallop/results/hole/f.svg) | Keep hole edges and island winding. Inspect max error and coverage where separate fronts rejoin. |
| Two disjoint, both seeded | [48 open pieces, finite](../../spikes/s1-scallop/results/disjoint/h0.svg) | [48 open pieces, finite](../../spikes/s1-scallop/results/disjoint/h1.svg) | [48 open pieces, finite](../../spikes/s1-scallop/results/disjoint/h2.svg) | [48 open pieces, finite](../../spikes/s1-scallop/results/disjoint/mesh.svg) | [48 open pieces, finite](../../spikes/s1-scallop/results/disjoint/f.svg) | Require a source on each selected component and keep component IDs through chaining. |
| Two disjoint, one unseeded | [Detectable, one unseeded component](../../spikes/s1-scallop/results/unseeded/h0.svg) | [Detectable, one unseeded component](../../spikes/s1-scallop/results/unseeded/h1.svg) | [Detectable, one unseeded component](../../spikes/s1-scallop/results/unseeded/h2.svg) | [Detectable, 325/650 vertices unreached](../../spikes/s1-scallop/results/unseeded/mesh.svg) | [Detectable, 325/650 vertices unreached](../../spikes/s1-scallop/results/unseeded/f.svg) | Report missing source IDs or an explicitly excluded component before generating guides. |

The fin's second-order wide band still silently short-circuits at 22.9859 mm
p95. The thinner first-order band reaches 0.0152 mm p95 on this fixture.
[Wide band, order 2](../../spikes/s1-scallop/results/fin/f-wide-band-order2.json)
and [thin band, order 1](../../spikes/s1-scallop/results/fin/f-thin-band.json).

## Interface, risks and acceptance

Make working-mesh representation a **T1 requirement in `chipwise-geom`**
under plan §4.1. WP-27 supplies the target length and source policy. Any solver needs interior degrees of freedom at the requested
stepover. The common preparation supplies original face/edge provenance,
selected-region connectivity, source eligibility and a tolerance
receipt. Conformingly subdivide where the representation lacks support.
General geometry-changing repair and H1 isotropic remeshing remain T2.
Represent seam stitching explicitly as a tolerance-checked T1 import
operation where CAD provenance justifies it.

Freeze `SurfaceField` around a prepared surface, source vertices, edge
intervals and owned part-frame point projections, and an optional
positive scalar metric. Return one arrival per working vertex,
component and source residual diagnostics, stencil and gradient
quality, and resource receipts. Source and chart winding semantics
persist through extraction. Reuse prepared adjacency/stencils across
passes. Heat’s Neumann factors are reusable for source edits with fixed
topology, time and metric. Changing conformal mass or time changes the
heat factor; Poisson stiffness can be reused when topology and pins
agree. F reuses its band across speeds and sources, and marches anew.

An ambiguous seam requires provenance or an explicit region split.
Check field support, region components, source residuals, actual
guide coverage and fit independently. Report bounded unfolding
fallbacks and reject paths that fail crest or coverage replay. On a
regular valid chart, use the plan’s constant stepover with slope
correction when field or extraction checks fail. Keep `faer` out of
WP-27 while mesh marching is the default. The H2 comparator needs
sparse Cholesky and can be revisited if contour jitter on smooth curved surfaces
becomes a limiting acceptance criterion.

Add WP-27 acceptance cases for the unsupported planar face, a mismatched
seam, periodic oblique fronts, seeds on both sides of an island, the
well-shaped convergence curves, concave tool-fit rejection, and the
tilted swept-envelope mutation. Verify posted moves independently.
The measured field and guide pipeline is provisional headroom against
the full 20 s mold gate. Contact, clearance and linking are separate
stages and still need a timed integrated run.

## Verification and reproducibility

The matrix was generated with the supplied locked dependencies on the
Apple M4 Max. Every timed row uses three fresh release workers. One-minute
load spans 3.88–11.24. The U+W field total sums the phase medians. Planner measures
geometry, the field passes, metric and level extraction. Replay and plotting
are outside the planner timing. The locked release suite passed 42 tests. The 624 JSON receipts
matched byte for byte apart from timing in two independently generated
full matrices. The timed bundle is 4,757,774 bytes.

[Per-case tables, convergence orders, failure figures and JSON](../../spikes/s1-scallop/results/summary.md) · [Rerun instructions](../../spikes/s1-scallop/README.md)

[Heat method](https://www.cs.cmu.edu/~kmcrane/Projects/HeatMethod/paperTOG.pdf),
[intrinsic triangulation](https://www.cs.cmu.edu/~kmcrane/Projects/NavigatingIntrinsicTriangulations/),
[intrinsic mollification](https://www.cs.cmu.edu/~kmcrane/Projects/NonmanifoldLaplace/),
[triangle fast marching](https://www.cis.upenn.edu/~cis6100/Kimmel-Sethian-geodesics-98.pdf),
[narrow-band weighted distance](https://www.sciencedirect.com/science/article/pii/S0021999101969104).
