# Guided ball finishing between two curves

## What would justify another pattern?

A machinist wants the marks on a changing strip to follow both sides. One global raster cannot turn with the strip. Segmenting it can improve the direction at the cost of interruptions. Require measurably better alignment on a bending strip and eccentric rims at comparable sampled finish, test a straight control, and challenge the winner on geometry withheld during selection. Reject a missing band or unexplained interruption. Keep tool orientation independent of the guides.

## Alternatives

[Autodesk Morph](https://help.autodesk.com/view/fusion360/ENU/?contextId=MFG-REF-3D-MORPH-CMD) accepts open or closed curves. Its Simple and Closest choices motivated testing length and proximity pairings. It exposes horizontal pitch or a count. [Fusion Blend](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-MULTI-AXIS-BLEND-READ.htm) also asks for drive surfaces and uses the first pick to choose the starting side. [Autodesk Geodesic](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-MULTI-AXIS-GEODESIC-STEPS.htm) distinguishes blending drive curves from merging offsets. [Mastercam Unified](https://www.mastercam.com/community/blog/5-ways-mastercam-2023-makes-your-life-easier/) groups two curves for a Morph cut pattern. These are references for the controls. We have no equivalent Fusion program or cycle measurements.

[Coons reparametrization](https://www.sciencedirect.com/science/article/pii/S0924013603000621) builds a new parameter domain around trims. Here the projection gives one domain across several CAD patches, under the explicit restriction that their tool view is single valued.

[Iso-level curves](https://arxiv.org/abs/1811.07580) permit joint optimization of scallop, length and smoothness. [Heat diffusion](https://arxiv.org/abs/2004.09136) offers a route to offsets on irregular meshes. A [Poisson field](https://arxiv.org/abs/2009.02660) can follow locally preferred directions, and [SFRUNet](https://arxiv.org/abs/2612.31167) learns a stream function on B-spline surfaces. For holes, [Shen, Xu and Zhang](https://www.sciencedirect.com/science/article/pii/S1526612526008625) use a conformal slit map and a spiral. Their [topology-preserving field study](https://arxiv.org/abs/2512.22502) tackles zero gradients where passes can branch. Both enable a different contract in which the lay can turn around an opening.

For exactly two rails, the operator also wants every pass to start and end at the corresponding ends, or to make one complete turn. A global field would still need those boundary conditions and tests for missing branches and uncut bands. We tested two direct pairings first. A useful next comparison would constrain a field to both rails while allowing row count to vary on a severe taper. Reject it if branch ends reintroduce visible seams or missed samples at matched residual.

## Comparison

Run `cargo run --locked --profile quick -p chipwise-ops-surface --example guided_study`. Append `-- --figure > strokes.svg` for the cutter-center comparison. The [source](../../crates/chipwise-ops-surface/examples/guided_study.rs) defines the surfaces, masks and independent scorer. All dimensions are mm. Aim for a 20 µm residual on a zero-allowance surface with a 6 mm ball. The bending strip spans 52 mm, with sinusoidal center and width 3.5–8.5. Closed rims have radii 11 and 17 and centers offset by (2.5, −0.5). Both ride on a trigonometric height field with changing slope and curvature. Use a flat 48 × 6 strip as the straight control.

Pair equal fractions of projected length or project each pair’s midpoint back to both sampled rails. Compare full boundary rows with half-space margins. Test 0.6, 0.5 and 0.4 mm steps. Give the actual Parallel generator up to 32 overlapping patches on the bend and 64 on the rims, each aligned to its local center chord. Allow two extra continuous traces of the boundary curves. Apply the same exact analytic normal offset and graph projection to every candidate. No fixture, protection, stock or linking restrictions in this comparison.

At 385 × 81 stations per layout, intersect the design normal with each relevant finite swept ball including both caps. Score the first hit against the design, count all samples over target and flag gaps beyond 0.5 mm. Compare the direction of the winning cutter movement to the analytic longitudinal tangent modulo reversal. Percentiles weight stations equally, without area correction. The test samples the prescribed lay and normal residual. It cannot bound the continuous surface. In-row turns exclude transfers.

Use 900 mm/min for cuts and short links. Beyond twice the pitch, count another entry and use 4,000 mm/min on the gap. Charge every entry, including the first, a 3 mm lift at rapid and a 3 mm return at 300 mm/min. Also try nearest-end sequencing, freely reversing and interleaving strokes across separate patches. Report the cheaper estimate. Omit acceleration, stock obstacles, post rounding and tool deflection. Generation time is the median of five runs excluding scoring and reordering.

## Construction

Use a fixed operation plane. Orient open ends by the shorter total join. Align closed winding and minimize RMS distance over periodic phase. The first implementation sampled that objective at 128 stations. A circular guide with twice the vertex count of its mate displaced the optimum. Integrate squared rung length exactly on each pair of linear intervals instead. Bracketing still samples 128 phases, so exceptionally sharp local minima can escape. Reject ties, pinches and crossings. The signed Jacobian on each bilinear cell is affine, so test all four corners for one strict orientation and validate the full boundary.

With radius r, target h and planning tolerance t, take the smaller of the requested step and 2√((h−t)(2r−h+t)). For the target here, t = 0.010 mm gives a 0.48949 mm cap. Center the family inside the strip. Increase the common row count until twice each sampled transverse half-step is within the cap, measured at both surface points and normal-offset ball centers. This spends extra cuts at narrow ends. The locator and link checks still run. Compare linked cutting capsules against the requested normal allowance at the guides, on each named row and halfway between rows. A neighboring pass cannot substitute for a missed row. Check the lower normal limit against every nearby cutting capsule, including on a station assigned to a particular pass. Finite samples, a mesh and a pre-posting survey cannot establish the maximum physical crest.

## What changed

In 99 layouts, every curved Parallel case without the extra boundary strokes left witnesses above 20 µm. The closest misses were two samples on the bend and six on the rims. Every case in the table passed all 31,185 witnesses. The Parallel alternatives below include the extra strokes. “Peak” includes both ends and edges. Counts and links are in original order, time allows optimistic reordering.

| Job and method | Rows / entries | Cut / links mm | Lay p95 | Peak µm | Model s | Generate ms |
|---|---:|---:|---:|---:|---:|---:|
| Bend, 4 patches at 0.6 | 54 / 17 | 650 / 238 | 19.54° | 16.63 | 56.4 | 0.69 |
| Bend, 32 at 0.6 | 306 / 38 | 698 / 478 | 7.01° | 17.80 | 68.8 | 0.76 |
| Bend, 32 at 0.4 | 460 / 42 | 1,001 / 502 | 7.07° | 7.87 | 89.7 | 0.89 |
| Bend, guided 20 µm | 19 / 1 | 1,088 / 8 | 1.94° | 7.85 | 73.7 | 1.55 |
| Bend, nearest 20 µm | 18 / 1 | 1,031 / 8 | 2.52° | 8.75 | 69.9 | 4.20 |
| Rims, 16 at 0.6 | 165 / 19 | 1,138 / 254 | 11.27° | 15.58 | 90.2 | 0.84 |
| Rims, 64 at 0.5 | 776 / 65 | 1,521 / 758 | 3.93° | 10.81 | 143.2 | 1.14 |
| Rims, 64 at 0.4 | 961 / 68 | 1,845 / 769 | 3.90° | 6.91 | 180.9 | 1.27 |
| Rims, guided 20 µm | 18 / 1 | 1,617 / 3 | 1.61° | 9.26 | 108.7 | 0.88 |
| Rims, nearest 20 µm | 18 / 1 | 1,615 / 3 | 1.53° | 9.23 | 108.5 | 3.64 |

Nearest slightly improved direction on the rims. Its largest turn on the bend was 6.44° against 0.99° for length pairing, with 1.88 µm of undershoot against 0.02 µm. On the rims the turns were 1.95° and 1.47°. Choose length pairing for smoothness. Centering a fixed 0.6 mm family matched straight Parallel at ten rows, zero lay error and 15.04 µm, saving the extra pass required by tracing both rails. With a 20 µm objective the reserve adds three rows on that flat control.

Segmented Parallel can win on modeled time. A simple lay or a strongly tapered strip with little concern for joins can favor it. The guided advantage is fewer seams and better direction at a comparable peak, even after allowing free section boundaries and optimistic interleaving. Timing here measures layout on one shared NixOS workstation. The analytic graph omits CAD trim proofs and linking, so only compare it within the table.

## From an edit to motion

Use [Finish faces → Guided finish](../../cam/API.md#guided-ball-finishing). Its native method needs a separate identity because the two chains direct a ball contact stroke. Parallel interprets chains as limits and also accepts other tool profiles. The guides never determine the tool tilt. The same projected construction operates relative to the locked tool axis at a side index.

Validate a single upward sheet. Test projected triangle interiors for overlap before taking their union. Check the strip for internal holes independently of the sampling stations. An interrupted variant with a 0.8 × 0.8 through hole crossing only some strokes refuses the whole strip. The current pattern requires every row and does not define a cut connector around a hole. An extra sheet hidden between stations, a missing face, a guide at another height, a fold, crossing guides and a tie in open endpoint orientation also refuse.

The first run along the held-out open strip placed both ends of every row exactly on a CAD trim. All 867 finite sweep samples passed, but 16 source intervals lacked proof of continuous contact. Preserve that check. End open strokes just inside the strip, limiting the retreat by the sampled pitch and remaining flat-ball reach at the requested residual. Keep the original edge witnesses. Closed rows keep their seam. The normal chain still checks contact, collision and entry. A closed strip over a solid blank can require a prepared opening or explicit permission for a cutting ramp.

## Independent contact challenge

The pairing, cutter, cap and objective were chosen before receiving this case. Two tangent cylindrical patches of opposite curvature span 3.6 × 24 mm. Both radii are 18 mm. Their common tangent rises at 0.09 rad. One guiding edge is split into 7 and 17 mm lengths and the opposite edge is continuous. A [test builder](../../crates/chipwise/tests/guided_finish/tangent/solid.rs) writes one STEP product for both imports. `PartBuilder` returns an already meshed part and offers no corresponding precision argument.

The default import initially passed the mesh survey. At the true section through that surface the decoded cutting capsules reached 21.73 µm below the convex side and left up to 31.69 µm on the concave side. The flat estimate for the 0.45 mm pitch was only 8.45 µm. The surface representation must be part of the decision.

The automatic import requested 24.49 µm deflection. The resulting five drive triangles had errors from −22.97 to +22.97 µm at centroids and edge midpoints projected onto the reference normals. Two curved patches had become one slope. To separate this from a pass error, change only the same job’s model limit to 3 µm, the tessellation share of the 10 µm finishing tolerance. Keep the same STEP checksum, guides, 0.6 mm maximum step, 20 µm objective and cutter. This time there were 17 drive triangles, measured within 2.25 µm of the reference, and nine rows.

At each of 13 sections including the ends and both sides of the rail split, bisect the intersection of the analytic normal with the decoded ball capsules at 5 µm and 2.5 µm intervals across the strip. Only cutting moves can satisfy coverage. The first sampling has 9,373 points and the second has 18,733. At the finer sampling the flat estimate from 0.4 mm nominal pitch is 6.67 µm.

| Index | Lowest point µm | Convex peak µm | Concave peak µm | Missing | Change in overall peak with finer sampling |
|---|---:|---:|---:|---:|---:|
| Setup Z | −2.22 | 8.12 | 8.21 | 0 | 0.03 µm |
| A +10° | −2.29 | 8.22 | 8.24 | 0 | <0.01 µm |

On a [two-patch saddle](../../cam/fixtures/coupons/make_saddle.py) with straight guides, nominal 14.70 µm produced 112 facets and sampled normal errors up to 13.02 µm. The original contact path refused 132 uncertain intervals. At 3 µm, 638 facets stayed within 2.99 µm at those probes. Independent evaluation against z = xy/25 put 10,201 posted-motion samples between −2.02 and +8.73 µm, with zero misses. Changing to a 3 mm ball, leaving 0.10 mm along the normal and increasing blank height by the same amount kept all 10,201 samples between −2.39 and +9.43 µm relative to that allowance.

Require the current nominal deflection to fit the tessellation share on curved STEP faces. The refusal identifies the current and required values and directs the operator to Model → Mesh precision. No extra part or hidden retessellation. Planar support has zero normal chord error and still undergoes trim and rim checks. Nominal precision alone cannot prove a continuous error bound. A coarsely imported but locally accurate curve can be refused.

## Native path and replay

Run `cargo test --locked --profile quick -p chipwise --test guided_finish -- --nocapture --test-threads=1`. The [test](../../crates/chipwise/tests/guided_finish.rs) constructs the solids, saves the picks, then runs planning, verification and export. Unless noted, the generic mill uses a 6 mm ball, 900 mm/min feed, 300 mm/min plunge and 5,000 rpm. The blank is the bounding box plus 0.02 mm on top. No fixture or finish leads. The eccentric ring, sector and saddle explicitly permit cutting ramps. Removing that permission on the ring refuses the approach. The indexed wave uses the A-table model.

Both eccentric controls use radii 4 and 9 mm with 1.6 mm offset. The open strip spans 90°. The closed rims have seams 0.81 rad apart. Invert the analytic circle family at decoded stroke midpoints and compare its tangent to motion. Test 5,929 normal witnesses on each part including both rims. Count distinct cutting runs and entries following rapid or retract. The motion total is the decoder’s model for the whole setup. Plan time is a single cold `Engine::plan` call excluding verification. Both differ from the analytic comparison above.

| Case | Runs / entries | Cut / rapid / other mm | Lay p95 | Max turn | Peak µm | Motion s | Plan ms |
|---|---:|---:|---:|---:|---:|---:|---:|
| Sector | 13 / 1 | 132 / 19 / 15 | 0.40° | 1.69° | 10.06 | 22.4 | 228 |
| Ring | 14 / 1 | 572 / 19 / 15 | 0.39° | 2.03° | 9.31 | 88.0 | 805 |
| Straight Parallel | 50 / 1 | 2,000 / 19 / 53 | 0° | — | — | 165.6 | 706 |
| Straight guided | 50 / 1 | 1,993 / 19 / 36 | 0° | — | — | 161.0 | 751 |

There is a cost to checking the lower limit. An earlier run checked only the assigned cut at each named row, leaving the intervening probes to detect any other pass. With a 4 mm ball and 0.15 mm pitch, an extra cut 10.8 µm low passes both halfway probes at 10 µm tolerance. The [regression](../../crates/chipwise-ops-surface/src/guided/tests.rs) now detects it on the row itself. Planning the ring went from 655 to 805 ms between the two snapshots. The unchanged straight Parallel control also went from 636 to 706 ms, so these single runs cannot isolate the cost.

Swapping both guides and reversing one changes the program. Each edited program matched a fresh engine byte for byte, with no sampled band misses. On the 40 × 30 planar face at fixed 0.6 mm step, all 50 row centers agreed with Parallel to 1 nm at mid-span. The guided endpoints stop 0.075 mm inside each end. All accepted tests required a posted file, complete stock replay and zero stock collisions. No physical cutting or surface metrology was performed.

Keep this as an experimental method for one continuous visible strip. Its strongest benefit is control of lay with fewer joins. It can spend more time in narrow regions. Neither the guide projection nor the finite envelope survey proves finish between samples, and a cutter, holder or index can still block the approach. Validate the model, stock and posted motion on the actual job.
