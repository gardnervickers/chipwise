# Surface contact and continuous Parallel finishing

A face specifies where the tool touches the part. A contour can instead specify
where the cutter must fit. Those choices give different answers on the same
inclined, perforated face. The distinction matters at any fixed tool direction,
including an indexed setup on a rotary table.

## Machining across openings

On Dec 19 we enabled **Machine over holes and pockets** by default for
selected finishing surfaces. The earlier trials below used interrupted
surfaces. Turn the option off to reproduce that behavior.

[Fusion's surface groups](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUIDFCF0C83A-507A-48E3-9F08-15F104B20CBF.htm)
provide a useful unit of control. [Autodesk describes](https://www.autodesk.com/products/fusion-360/blog/november-2025-product-update-whats-new/)
an opening enclosed by one or several faces within a group. Chipwise
applies that rule independently to each Machine group and to the remaining
selected faces. With a whole-model target, assign a Machine group to
choose the enclosing faces. A group can inherit, enable or disable
continuation. Splitting the rim between groups breaks its enclosure.

The [rim walk](../../crates/chipwise-geom/src/mesh/opening.rs) cancels
shared edges, traces inner loops and checks which way the part turns at
each rim. This distinguishes a recessed opening from a raised pad.
Planar loops get a constrained triangulation. For curved rims we
[extend the underlying STEP surfaces](../../crates/chipwise-cam/src/engine/next_surface/openings/extension.rs)
and refine the patch against the supports. If a detected rim cannot be
extended unambiguously the operation reports the affected face. A
temporary mesh drives the passes. The physical part, fixture checks,
incoming stock and replay keep their original geometry.

### Undrilled V29 at A180°

I kept the same two operations, Ø6 mm Adaptive followed by Ø6 mm ball
Parallel across two 45° bevels. The row spacing was 0.25 mm and cutting
feed 600 mm/min. Each bevel had two enclosed bore mouths.

| Measure | Off | On |
| --- | ---: | ---: |
| Parallel rows across both bevels | 46 | 46 |
| Cutting strokes along those rows | 130 | 46 |
| Crossings through the four openings | 0 | 84 |
| Stock samples remaining 0.025 mm above the continued surfaces | 4,883 of 7,860 | 0 of 7,860 |
| Estimated Parallel time | 144.3 s | 145.9 s |

For the stock check I replayed posted motion and sampled 1,965 locations
per opening on a 0.1 mm projected grid. In both runs the finishing cutter
missed all probes 0.02 mm inside the continued surfaces. Adaptive had
already cut through some of those locations inside the nominal holes.
Both runs also cleared the 5,430 samples on the actual bevels at +0.025 mm
and left their −0.02 mm probes intact. The off program matched the previous
program byte for byte. Enabling just one bevel gave 23 continuous strokes
on that side and 65 pieces on the other. These are sampled software
checks. They do not establish cutting loads or physical surface quality.

An independent plate with a rectangular pocket and a circular bore had
13 and 11 crossings at the expected plane. Neither its open slot nor its
raised pad received a patch. A bore through a ridge had 16 crossings at
the expected ball height. The largest absolute tool position errors at
the sampled sections were 0.0021 mm across a plane and tangent fillet
and 0.0094 mm on a cross-drilled cylinder, rounded up. Waterline on the
V29 produced 72 crossings at the expected bevel height.

## How the cutter reaches a face

For a face inclined by θ from level, let R be cutter radius, r corner radius
and a the allowance along its normal. For a flat, bull or ball tool on a
nonlevel upward plane, the axis lies R − r + (r + a) sin θ from the surface
point along the projected outward normal. The tip can be r (1 − cos θ) below
contact. At a level face the whole flat of the cutter can touch and there is
no unique lateral direction.

[Surface extent](../../crates/chipwise-cam/src/operation_targets/surface.rs)
pairs each upward facet's lowest point with its own slope. A lower facet
with at least as much tip drop covers the same depth for every cutter.
Only the remaining pairs need to survive until the tool is known. An
upright wall drives the tool's side. Its foot sets the default final level
without asking the nose to roll underneath. The resulting tool-tip limit
applies to Parallel, Waterline and both bands in Steep and Shallow.
An explicit bottom and any workholding limit still constrain the tip.

On planes with a constant support offset, Parallel projects the translated
trim, including holes. Keeping the original shadow in the row domain as well
can generate many rows that only roll around the same rim. Varying support,
nearly upright faces and patterns with mixed projections keep a conservative
search. The contact and clearance checks still use the complete part.
A selected face can share an exact contact with the adjacent face returned
by the locator. Resolving this tie uses coordinate roundoff and retains the
actual witness. A separate surface within machining tolerance stays separate.

A model scope searches beyond the model bounds where the cutter needs that
reach. An explicit outline keeps the cutter inside its projection. An
additional boundary can trim that area with adjustable containment and
offset. A box fitted to model edges follows those edges when the tool is
reoriented. A rectangle typed in tool coordinates retains its coordinates.

## Search cost

[GuideFootprint](../../crates/chipwise-camcore/src/pattern.rs) describes how
a pattern builds its guides. Parallel needs projected contact positions.
Waterline and Scallop compute their own contacts on the level set or mesh, so
the unshifted shadow suffices. The default for a pattern that can mix the
two kinds of guides includes both. These choices have different cache keys.
The same contact, avoidance and containment rules apply to the resulting poses.

The first mixed search swept all three sides of every triangle. On a line
parallel to a constant shift, only the forward end of each covered interval
extends the footprint. The [reach calculation](../../crates/chipwise-camcore/src/select/reach.rs)
therefore skips edges inside a patch with the same tool offset. It retains
hole rims and edges between different offsets. A creased patch tests the
same coordinate appearing under different vertex indices. A perforated
plane with a 3:4:5 slope has 125 mm² of projected search area at both mesh
densities. Tripling linear resolution triples the number of swept edge
triangles while the original surface triangle count grows ninefold.

Thin triangles can amplify roundoff in the computed normal. Compare the
resulting support displacements in millimeters at the resolution of the
projection. Coincident trims share a shifted vertex only when each raw
support is within that bound. Charge the largest displacement to the
selection's tessellation budget. This changes where we search for rows.
Contact witnesses and clearance checks keep their original tolerances.

The 45° Scallop coupon exposed the cost of the extra sweeps. A local quick
build spent 102 seconds planning the first version and under half a second
after the change. Both runs measured 64 inter-pass crests in the same
0.025172–0.025298 mm range. These single-run timings diagnose the projection
cost. They are independent of the V29 machining estimates below.

## How rows connect

An uncovered opening splits a row into separate cutting strokes. Zig-zag can sweep one
side of the opening and return on the other. The linker builds directed
candidate connections between nearby row ends, compares monotone path covers
in both directions with the ordinary order and checks the resulting links
against the same stock and obstacles. It compares breaks, plunges, ramp
length and travel only for complete candidates with matching directed cuts.
For an odd number of alternating rows both sweep orders can start at the
same blocked side. When a run allows reversal and the directed attempts
miss cuts, the linker can reverse the independent run end to end and check
the new approach, links and departure against the scene.
One-way and explicit pattern order keep their requested direction and order.
A tangent biarc can join staggered rows in space. Its extension has a separate
limit from the transverse step. The normal link, collision and entry policies
decide whether a proposed turn survives.

Related work includes [Held's machining graphs](https://www.cosy.sbg.ac.at/~held/projects/pocket_zig/pocket.html)
and [Chen et al. on zig-zag paths](https://people.iiis.tsinghua.edu.cn/~jianli/paper/zigzag%28version%202%29.pdf).
The comparison here is between Chipwise variants. The [Fusion archive](roughing-breadth/README.md)
covers roughing and supplies no matched finishing program.

## Measurements on a two-bevel part

The software trial used V29-ZSA in 6061, chuck only, with two interrupted
45° bevels 8.061 mm wide. A separate checker replayed posted motion at 2,717
and 2,713 sample points on the two STEP faces. A cleared sample means material
was removed at a specified distance out along the face normal. A second
sample 0.02 mm inside checks for overcut at the same location. This is a
sampled result, with no claim about every point, machine dynamics or physical
surface finish.

| Control | Before | After |
| --- | ---: | ---: |
| A180°, Ø6 ball, 0.25 mm stepover, samples cleared at +0.025 mm | 3,266 / 5,430 | 5,430 / 5,430 |
| First tangent row from the low rim on the first bevel | 3.14 mm | 0.14 mm |
| A135° and A225°, Ø3 ball, 0.16 mm stepover, entries across both operations | 16 | 6 |
| Same indexed operations, nominal ramp travel time | 77.7 s | 12.6 s |
| Same indexed operations after an extra roughing pass at each angle | 32.6 s | 8.3 s |

The first two rows compare the original projected footprint with the
corrected contact search. Each side was planned separately after Adaptive
at A180°. Combining both sides in one Parallel operation at 600 mm/min also
cleared 5,430 samples at +0.025 mm. Neither test reached any of the inner
samples. An intermediate approach swept the whole original shadow too. It
made eight additional strokes along the upper rim of one bevel, about 237 mm.

The indexed comparison uses the earlier ramp policy, with the original face
boundary corrected so both jobs cover the same faces. It uses 500 mm/min cutting and
150 mm/min ramp feed. Times sum programmed descending feed moves with lateral
travel and exclude vertical moves. The final indexed job cleared all 5,430
samples at +0.025 mm. Ø3 and Ø4 flat cutters also reached both faces when
indexed square to the bevels after stock preparation. Tool size, entry room
and chuck access still matter. A coarse flat cutter step on a slope can
leave pronounced steps even when every requested row is present.

Without surface continuation the open holes interrupt contact. Clearing a
counterbore to depth remains a separate machining objective. A face pick
alone cannot prove that the incoming material in the opening is clear.

### Earlier entry policy

Four of the six indexed entries descend while moving laterally. Two approach
at constant height. To separate travel from cutting, replay the posted
program in order from the original blank, recording which move first
intersects each material sample. For the descending moves intersect the
moving ball and flute with each new sample to find its radius at first
contact. Repeat with a shifted grid.

| V29 Ø3 ball, two indexed operations | 0.055 mm grid | 0.040 mm grid |
| --- | ---: | ---: |
| Descents removing sampled stock | 4 of 4 | 4 of 4 |
| First straight descent, material removed | 2.785 mm³ | 2.755 mm³ |
| First straight descent, nearest sampled contact to tool axis | 0.023 mm | 0.019 mm |
| First straight descent, median contact radius by volume | 0.945 mm | 0.935 mm |

The 500 mm/min portions of these descents removed no sampled material.
The 150 mm/min portions did. Both grids put some contact close to the
center, where [cutting speed falls to zero](https://www.harveyperformance.com/in-the-loupe/ball-nose-milling-strategy-guide/).
The nominal 10° angle came from the former surface finish default. Short straight
segments approximating the helix reached about 10.05° in the posted file.
The job's generic ball mill has no documented ramp limit. A
[manufacturer limit for a specific ball mill](https://www.sandvik.coromant.com/en-gb/product-details?c=1b230-0300-xa+1630&m=6259427)
does not transfer to every tool of the same diameter. These volume samples
cannot establish chip load, tool life or an acceptable entry angle.

## Entry and exit on prepared stock

The surface operation specifies the area, allowance and traversal. It
expects the operator to have prepared the stock. The linker still checks
the actual incoming stock and the scene for each approach. An opening in
the selected face says nothing about whether the hole was drilled.

The [access settings](../../crates/chipwise-cam/src/engine/next_surface/access.rs)
apply at any fixed spindle orientation. Automatic leads use the directed
3D tangent at the end of a stroke. The entry search tries both sides of
the tangent, including banked quarter and half turns. Near a trimmed edge,
the normal can come from the adjacent wall. Using its sign to discard a
whole side lost the only level approach on one bevel. Custom leads use
the same local tangent. A turn directly joining two strokes consumes both
ends, so the linker waits to commit a departure until it knows whether a
turn fits.

A clear start point alone is insufficient. An early prototype covered
both bevels but entered stock on an 82.5° descent. The
[roll comparison](../../crates/chipwise-camcore/src/link/links/runs.rs)
uses swept prefixes to bound how much of each arc could be cutting.
When a roll adds descent beyond the cut's own slope, the portion moving
more along the spindle than across it must clear stock. This geometric
rule is independent of a tool's permissible ramp angle. A separate
cutting ramp or helix requires an explicit opt-in, initially set to 3°.
The ramp angle does not constrain leads, cutting strokes or row turns.

The workbench reports separate durations for ramp and plunge moves using
the same motion types displayed during playback. Previously the ramp
counter included straight plunges. That reported 4.44 s of ramps on the
single-index Parallel job even though it had three plunge moves and no
ramp moves. Neither duration measures time in material. The stock replay
below answers that question independently.

The [route comparison](../../crates/chipwise-camcore/src/link/routes.rs)
favors full coverage over the preferred start and end. Those points are in
part coordinates. Eligible loops can change seam, and disconnected strips
can use different sweep orders. When two orders miss different strips, the
linker can propose a combined order and check it from the original stock.
When positioning a raster, the linker can move individual boundary strokes
or entire connected runs on the complete route. It preserves the relative
order of the other strokes, including split passes. Moving a stroke on the
original incomplete order can leave an unrelated corner inaccessible.
Each attempt builds its own links. A rejected cut keeps its cause and a
bounded sample of the omitted geometry for display.

### Replaying the same strokes

This comparison starts with the corrected face boundaries and continuous
row scheduling above. Simply disabling cutting ramps lost 51 of the
130 strokes at A180°. With automatic leads and run scheduling, both
programs preserved the complete multiset of directed cutting segments
including their tags, rounding coordinates to seven decimals. Each cleared
all 5,430 stations at +0.025 mm with no sampled cut at −0.020 mm.

| Posted finish only | Directed cuts | Feed time before → after | Rapid moves before → after | Material first reached while descending |
| --- | ---: | ---: | ---: | ---: |
| A135° and A225°, Ø3 ball, 0.16 mm step | 8,800 | 291.82 → 286.91 s | 22 → 13 | 3.18 → 0.00 mm³ |
| A180°, Ø6 ball, 0.25 mm step | 3,972 | 173.29 → 133.79 s | 37 → 18 | 103.11 → 52.85 mm³ |

Feed time sums posted feed lengths divided by programmed speeds. It
excludes rapids and controller acceleration. For volume, replay the NC in
order on a 0.05 mm grid, label each sample by its first removing motion and
sum samples reached during descending feeds in the finish operations.
At A180° the remaining 58 descents removing material each connect adjacent
rows, moving 0.25 mm down and 0.25 mm across the bevel plus any shift
along the row. The longest is 0.471 mm. No purely axial descent removed
sampled stock. Zero samples cannot exclude contact between grid points.

Moving the implicit bottom by less than 10⁻¹² mm between two builds
changed which route covered the bevels. On the same executable I tried
both depths as overrides, the analytic depth and perturbations of ±1 nm
and ±1 µm. All seven kept the same 3,972 directed segments to six decimal
places. One order used a complete sweep with five interruptions. The
other needed the combined order with six interruptions. The latter took
130.67 s of feed motion and removed 98.04 mm³ on descents. Repeating the
same job on the final build gave identical NC. An edit can change how the
rows are connected even if the requested surface cuts stay the same.

On the planned paths, all 584 joins between an arc and a cutting move
were tangent to five decimal places in degrees. The 96 joins on the five
control paths also matched. This measures the transition at the work.
The transitions from a rapid or clearance move to the outside of a lead
can still have sharp turns.

### Moving the first and last cut

With both positions set at A180°, choosing the nearest individual strokes
on the original order dropped one stroke. The complete order kept all 130
but missed the picks by 17.49 and 9.24 mm. Moving the two strokes on the
complete order brought the distances to 1.59 and 2.65 mm. It kept every
directed cut and added four interruptions to the raster. These distances
are measured from the selected points to the ball contact on the nominal
bevel. The picks express a preference among achievable endpoints.

[Clamped strips](../../crates/chipwise-camcore/tests/link/sweeps.rs) test
both outcomes. On two blocked strips the entire runs need to move. With
one strip open, the middle stroke can move independently while the blocked
strip retains its only usable approach. The tests rotate the part, clamps
and tool axis together.

### Preparing a uniform allowance

On the two-index job Adaptive left material 1 mm above the bevel at
1,672 of the 5,430 stations. In a separate trial, a Parallel preparation
pass at each index with 0.40 mm stepover and **Stock to leave** set to
0.15 mm reached every station at +0.20 mm and left every station at
+0.10 mm. The two final passes then reached every station at +0.025 mm.
No descending feed in the two final passes removed sampled material on
the 0.05 mm grid. The timing comparison excludes preparation.

### Separating access from depth on Waterline

I used the same two bevels, A180° and a Ø6 ball with a 0.25 mm stepdown.
The two changes below are independent. The preparation cut belongs to
the operator. The contact calculation belongs to the kernel.

- With the stock roughed out to setup X−31 mm, the directed strokes on one
  bevel started against uncut stock. The first rejected tip was at setup
  X−33.36, Y5.49, Z−9.25 mm, with 0.6 mm of stock above it. Extending the
  roughing boundary to X−37 mm allowed all 74 strokes with no cutting ramps.
  Keeping the original boundary and adding the two indexed preparation
  passes also worked. Both alternatives were replayed through posting.
  With neither preparation change, 35 strokes were omitted at the corrected
  depth. The rejected locations remain visible in the editor.
- With the extended boundary, stopping the tip at the bottom of the face
  left 340 of 5,430 samples uncut at +0.10 mm. The bottom of the ball
  needs to reach 3 (1 − cos 45°) = 0.879 mm lower. With that implicit
  depth, every sample cleared at +0.025 mm and none was cut at −0.020 mm.
  The 7,538 directed cut segments agreed with a manually calculated stop
  to within 10⁻⁹ mm. On the original short preparation, allowing a ramp
  opened another route, but it would not correct the depth error.

The two complete routes below have the same 7,538 directed cuts. Each
varies one setting from the short, incomplete job. These are workbench
controller estimates with rapids included, rounded to the nearest second.

| Choice | Adaptive | Waterline | Ramp time within Waterline | Total |
| --- | ---: | ---: | ---: | ---: |
| Keep X−31 mm and allow 3° cutting ramps | 5:51 | 23:17 | 18:21 | 29:08 |
| Extend Adaptive to X−37 mm and keep ramps off | 6:46 | 5:33 | 0:00 | 12:18 |

Totals use unrounded durations. Both routes also contain 15.52 s of
plunge moves. Spending about 55 s more on roughing saved 16 min 50 s
overall. This result depends on the room available at the ends of these
strokes. Chipwise leaves both the boundary and ramp permission explicit.

On a separate tilted plate, a ball with a 1.5 mm nose and a bull mill
with a 1 mm corner reached different last levels on the same plane. An
explicit stop held both tools to the same tip height. Extending *every*
side contact by the nose radius also drove a level 0.2 mm below the foot
of an upright shoulder. That approach was rejected. See the
[depth tests](../../crates/chipwise-cam/tests/surface_finish.rs).

Moving the start and end on a spherical cap and a banked plate kept all
six and eight closed levels respectively. The cap gained two segments
where its loops were split at the requested seams. Cutting lengths stayed
within 10⁻⁶ mm of their original 289.12 and 284.35 mm.

## Independent checks

- The bank coupon in [surface_finish.rs](../../crates/chipwise-cam/tests/surface_finish.rs)
  checks a model selection, a face, an explicit bottom and the distinction
  between a drive surface and its outline. At 0.5 mm stepover the inclined
  face still has 20 rows. The 14 rows inside a separate typed box retained
  their directed cutting segments.
- [Selection tests](../../crates/chipwise-camcore/tests/pipeline/selection.rs)
  turn a 3:4:5 slope, change cutter shape and allowance, then apply an
  explicit fence. A 0.4 mm strip tests both triangle orders and a distinct
  face just 0.0001 mm above it.
- A 40 × 30 mm plate interrupted by a Ø5 mm hole kept 9,129 directed
  segments over 52 rows at 0.6 mm stepover. Entries fell from nine to four.
  A spherical cap with a fixed bottom kept 25 rows and three entries.
- [Row scheduling](../../crates/chipwise-camcore/src/link/order/rows.rs)
  checks the graph matching against exhaustive small cases. The strategy
  does not perform an exhaustive search over all link orders.
