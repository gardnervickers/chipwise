# Chipwise and CAMlib on the same parts

**Removing two redundant facing rows reduced Chipwise's decoded Bracket
cycle from 192.43 to 161.08 seconds (16.3%).** The new path preserved
measured stock, engagement and release eligibility. CAMlib's faster
default took a much wider first bite. On closed pockets, shorter cuts
came with longer connections. On a sloping face, narrowing the raster
changed the finish at the high corner. Only the facing change earned
adoption in this study.

## What the numbers cover

The NixOS runs used Chipwise `6257ec71acdeb76a1e13d51a9ba219af61bdacd5`
with the additional Bracket job below, and external Rust consumers of
[CAMlib aaf4a6c](https://github.com/stevecad/camlib/tree/aaf4a6cabe8cd6cae5b4b6370a66211f8659c5bd)
without source changes. The archive SHA-256 was
`1e7b6940d3e283525760086ce660983a78f9d91c8671205087ac5671d1b455ee`.
The runs used two Rayon workers and Cargo profile `ci` except for the
Chipwise facing CLI, built with `quick`. The input recipes below identify the
fixtures and controls. Consumer programs and raw trajectories are external
to this checkout.

Compare within each row of each table. Table times integrate geometric
distance at feed plus a shared rapid speed within that experiment. The windows
exclude unrelated positioning. A sharp join is a tangent change of at
least 60° between consecutive fed motions, a reversal at least 150°.
These counts omit curvature within a move. Native move labels can include
different work. We examined cuts and connections together.

We screened for a correctness problem or at least 10% and one second of
potential savings. Adoption requires a second geometry, preserved coverage
and refusals, and no control regression exceeding both 5% and one second.
A missing motion, different target, failed coverage or unresolved clearance
precludes a speed ranking. These trials measure commanded motion and
modeled material. Planning latency, acceleration, real controller throughput
and physical machining remain unmeasured. CAMlib evidence stops at committed
motion and stock. The Chipwise [posted quality report](../../benchmarks.md)
adds decoded evidence under a separate stock model.

## Indexed facing

Use [Bracket](../../../cam/samples/bracket.step) and the
[indexed job](../../../cam/acceptance/quality/bracket-indexed.job.json)
with `chipwise-cam post` and CAMlib's `indexed::plan_setups`. Keep G54 at
model (0, 0, 25) and the X pivot at G54 Z20. Stock spans X ±60, Y −40 to
40.8, Z 0 to 25.8 mm. Face to model Z25 then Y40, carrying the first
result through the 90° index. Moving the datum to stock top changes depth.
Use the Ø25 flat envelope, 12.5 mm pitch, 2.5 mm transverse overlap and
5,100 rpm. Vary only the negative Y stock extension for the two wider blanks.

Measure from 7.9 mm above each floor over the first start to that height
over the last exit. Normalize horizontal and vertical feeds to 600 and
150 mm/min and rapids to 18,000 mm/min. Exclude the index and its approach.
CAMlib used a separately declared machine position (0, 0, 250), so even the
fixed-axis parts of the transfer differed by hundreds of millimetres.

Each cell gives A0+A90 row counts and the local subtotal in seconds.

| Blank width mm | Chipwise original | Chipwise revised | CAMlib default | CAMlib capped |
| ---: | ---: | ---: | ---: | ---: |
| 80.8 | 8+4, 189.791 | 7+3, 158.035 | 6+2, 124.833 | 7+3, 156.431 |
| 82.4 | 8+4, 189.791 | 8+3, 173.866 | 7+2, 139.57 | 7+3, 156.57 |
| 82.6 | 9+4, 205.622 | 8+3, 173.866 | 7+2, 139.59 | 7+3, 156.59 |

CAMlib's default first rows took 22.34 and 21.54 mm of fresh width on
Bracket. Chipwise took 9.15 and 6.273 mm. CAMlib's capped control
(`engagement_band = [0.01, 0.5]`) kept every fresh bite within 12.5 mm.
It distributed stock width evenly and extended the last pass outward.
Its final A0 centre spacing was 14.203 mm, above Chipwise's 12.5 mm maximum.
The similar subtotals on the original blank reflect different layouts.
Independently increasing CAMlib's requested X air
gap from 0.2 to 2.5 mm moved the default subtotal to 128.51 s. Its 0.01 mm
geometric tolerance adds a 0.16 mm guard at each end.

All rows spanned the stock length. Intersecting their strips with each
incoming rectangle gave full coverage even with radius reduced by 0.1 mm.
At 0.01 mm inset, dropping the last original Chipwise row on each face covered
every blank. Dropping two left gaps of 9.16 and 6.237 mm on Bracket.
CAMlib's carried volume bounds enclosed the exact 242,400 and 240,000 mm³
remaining. The [stock study](../stock-union/README.md) explains why a
zero sampled removal alone cannot authorize shortening a path.

### What changed in Chipwise

The [facing pattern](../../../crates/chipwise-ops-prismatic/src/facing.rs)
expands the section by overhang plus half a pitch to catch narrow tips.
Centering rows in that enlarged region can add a trailing pass. Changing
the pitch or centering fewer rows would also move the first bite.
`covered_prefix` keeps the original start and spacing. Before linking,
it checks whether consecutive full-length strips cover the incoming stock
enclosure and requested overhang on both sides. It uses actual endpoints
in the cutter plane, shrinking the radius by the operation tolerance plus
roundoff. Uncertain coverage, selected boundaries, guards and explicit
skim levels keep their rows. The normal linker and checked post process
the shortened path.

All three revised jobs passed checked posting and retained their first
and maximum bites. A90 intercut lifts fell from three to two. At 82.4 mm
the previous A0 row extended 2.55 mm beyond stock. Its 0.05 mm margin
over the requested 2.5 mm fell short of the 0.1 mm tolerance. The final
row stayed despite zero fresh width. At 82.6 mm the original layout had
already added another row, allowing one to be removed.

The revised `facing.rs` SHA-256 was
`5dfc008f101eb4c84bddea8f9c2dfdb8ee96fe20a7debbb7f4ac84065ddf6387`.
Run the [quality cases](../../../cam/acceptance/quality/cases.json) on
both builds with `python scripts/quality_bench.py run --out NEW_DIRECTORY`
and compare the two `quality.json` files. In this **whole-program** check,
Bracket fell from 43 to 37 moves. The two omitted rows accounted for
291.60 mm and 29.18 s of sampled air, leaving zero. The revised links
saved another 2.17 s. Both operations stayed eligible. First removal by
operation, remaining stock, measured excess, zero gouge and facing contact
samples agreed, including 69.5° mean and 90° peak contact. The rough and
finish pocket control was unchanged. A second candidate process repeated
the results apart from wall timings.

### Rotated facing challenge

Face `small-pocket.step` along Y with Ø10, stock X [−12.4, 13.15],
Y [−9.3, 10.7], Z [0, 7] and a 0.2 mm allowance over the Z6 deck.
Measure from and back to Z9.2. At 4.4 and 4.2 mm pitches Chipwise went
from eight to seven rows, reducing 27.984 to 24.462 s and 27.845 to
24.343 s respectively. Both preserved coverage, clearance and allowance.
Deleting one more row would leave strips 1.185 and 1.485 mm wide at
0.01 mm radius inset.

CAMlib's capped runs took six and seven rows (21.41 and 24.54 s).
CAMlib used 5,100 rpm and Chipwise used 6,000 rpm on this part, so
the comparison covers geometry and commanded travel only.
The six-row run took 4.258 mm on entry and spaced the final centres
5.418 mm apart. With both first bite and centre spacing capped at 4.4 mm,
six passes can reach only 26.4 mm. The 25.55 mm width, 1 mm overhang on
the far side and 0.1 mm guard already need 26.65 mm. Keep the seventh
row under Chipwise's spacing rule.

## Adaptive pockets

Use the first operation of the [editor job](../../trials/fixtures/editor-control/job.chipwise.json).
Import [small-pocket](../../../cam/fixtures/coupons/small-pocket.step)
and [pocket](../../../cam/fixtures/coupons/pocket.step) at 0.002 mm mesh
limit and bind the floor by bounds and area. The centered R3 pockets are
14 × 10 mm from Z6 to Z4 and 20 × 14 mm from Z10 to Z6. Supply exact lines
and arcs to CAMlib's `fixtures/operations/adaptive-pocket.json`, using
`engagement_front` and 0.1 mm height cells. Both use Ø4, 0.8 mm stepover,
0.2 mm wall and floor leave, climb, 6,000 rpm, 600 mm/min cut and
150 mm/min entry. Measure clearance to clearance at deck +5 mm with feed
height +1 mm and rapid proxy 5,000 mm/min.

Each pair below lists Chipwise then CAMlib.

| Job and maximum stepdown | Actual Z planes mm | Cut mm | Fed link mm | Total s | Sharp joins |
| --- | --- | ---: | ---: | ---: | ---: |
| Small, 3 mm | 4.2 / 4.2 | 152 / 142 | 52 / 70 | 39.48 / 41.65 | 2 / 16 |
| Larger, 3 mm | 8.1, 6.2 / 7, 6.2 | 736 / 674 | 234 / 304 | 136.68 / 141.54 | 4 / 62 |
| Larger, 1.9 mm | 8.1, 6.2 / 8.1, 6.2 | 736 / 674 | 234 / 303 | 136.68 / 138.90 | 4 / 62 |

The 1.9 mm control removes the difference between sharing depth evenly and
taking the full first step. Here 60 of CAMlib's 62 sharp joins involved a
link, including 20 reversals. Chipwise had no reversals but used 3,904 lines
and four arcs against 106 lines and 416 arcs, excluding helices. This
establishes a difference in planned segmentation. NC size and real motion
throughput would require the two posted programs and a controller test.

At 0.1 and 0.05 mm grid spacing, minimize tip Z inside the swept flat
cutter, excluding a ±0.01 mm radial boundary band. At 0.05 mm, Chipwise
left 0.2225 and 0.2300 mm² of target interior uncut on the small and
equal-depth trials. CAMlib left zero sampled area there. Neither had a
sampled CAD gouge or allowance overcut outside the band. Independent wall
normals at ≤0.05 mm spacing put worst corner leave at 0.22551 and
0.22942 mm for Chipwise versus 0.20026 mm for CAMlib. Both fit the
0.1 mm job tolerance.

Chipwise [reserves projection and offset error](../../../crates/chipwise-ops-prismatic/src/adaptive/levels.rs)
and [stops short of the domain wall](../../../crates/chipwise-adaptive/src/continuous/advance.rs).
The [gap classification](../../../crates/chipwise-roughing-adapter/src/level/plan.rs)
labels remaining reachable material after a cut. It cannot identify which
constraint stopped that cut. Both requested a 20% straight bite (53.13°).
CAMlib also accepted confined strokes at entry feed with a conservative
bound as high as 180°. Actual instantaneous engagement remains unknown.
When `max_corner_engagement_deg` was also set to 53.13°, CAMlib refused
the first small-pocket level at (−4, 2.8, 4.2) because the boundary
certificate was unresolved. The 200-motion prefix left 6.045 mm² of
target interior uncut at 0.05 mm pitch and has no comparable cycle.
The thinner skin on completed paths gives no basis for relaxing
either clearance or engagement checks.

### Offset boss challenge

Repeat the 1.9 mm recipe on [boss-pocket](../../../cam/fixtures/coupons/boss-pocket.step),
a 34 × 24 mm R4 pocket from Z12 to Z8 with a Ø6 boss at (5, 2).
Chipwise took 371.00 s with 24 sharp joins and no reversals. CAMlib took
387.73 s with 176 sharp joins and 14 reversals. Both cut Z10.1 and Z8.2.
CAMlib's `src/pocket_front.rs` rounds the level count up and clamps the
depth. Here `(12 − 8.2) / 1.9` evaluated to `2.0000000000000004`. The third
level repeated Z8.2 for 30 moves and 16.03 s with no additional removal
on the 0.1 mm grid. This explains most of the time difference. Omitting
those moves would require a new plan and exit check.

Chipwise returned to Z17 six times between cuts on the same level, four
times on the upper level and twice on the lower. CAMlib had no such
returns. Its fed links nevertheless totalled 1,179 mm against Chipwise's
980 mm. Direct chords between the Chipwise endpoints would span only
0.48–2.26 mm, but two intersected sampled live stock on the 0.05 mm grid.
Clearance to the boss including allowance was only 0.015–0.071 mm.
The [transfer planner](../../../crates/chipwise-roughing-adapter/src/native/drive.rs)
applies the 20 mm automatic stay-down limit to the routed path and honors
the requested Z17 minimum when lifting. Increasing `max_stay_down_mm`
to 100 preserved all 13,320 motions. With `CHIPWISE_CAM_LINK_DEBUG=1`,
all 178 proposed floor routes entered pricing and cost less than full
retraction. Eight arrivals lacked a proposal.

A diagnostic NixOS run matched the six same-level lifts to passes 79, 87,
88, 89, 180 and 181, preserving all 13,320 motions, replay and release.
The [adaptive join planner](../../../crates/chipwise-adaptive/src/continuous/join.rs)
rejected local connections on turn angle, clearance during the turn or
sweep constraints. For [longer connections](../../../crates/chipwise-adaptive/src/continuous/join/bridge.rs),
none of the six preceding cuts supplied an admissible exit. The next cuts
had 5, 6, 0, 0, 6 and 0 admissible approaches respectively. Without an
exit the planner never tried routing between them.

For all six passes the host followed the plan, received no floor route
to price or check against live stock and accepted the Z17 lift on its
first attempt. Changing the stay-down limit or price cannot recover
those routes. A different exit might work, but it would need the same
clearance and stock checks. Keep the transfer policy unchanged.

#### Follow-up on 2026-12-29

With `7ac903396` as the control, we changed how Adaptive finds a missing
exit or approach. It probes straight ahead and along the tangents of a
short turn for up to one cutter radius. Each new arm needs an unloaded
sweep inside the cutting domain and a landing with travel clearance.

Passes 87 and 88 stayed down in the released program. Same-level lifts
fell from six to four, sharp joins from 24 to 18 and the time proxy from
371.00 to 369.36 s. The domain blocked the sampled starts at 79. Stock
blocked the first steps at 180 and prevented a guarded exit at 181.
At 89 the planner now proposed a 31.81 mm return. The host applied the
20 mm cap before pricing it. Both plain pockets and the sensor bracket
retained byte-identical NC.

On [Switchback](../../trials/channel-trials.md#switchback), uncapped
**Stay low** took a 43.85 mm floor route around an island, removing four
sharp turns but adding 4.04 modeled seconds. Automatic and Stay low with
a 20 mm cap both lifted 2.4 mm. Replay found no collisions or gouge.
Sampled coverage held, including the same 0.49 mm² of boss-pocket
interior stock at Z8.2 on the 0.05 mm grid. Machine performance remains
unmeasured.

## Parallel finishing

Use the built-in [ball finish job](../../../crates/chipwise/tests/ball_finish.rs)
on [bank](../../../cam/fixtures/coupons/bank.step) and give CAMlib's
`fixtures/operations/parallel.json` the two triangles of Z = 0.09(X − Y)
over X,Y ±5 mm. Stock extends from Z−3 to 0.92. Run X and Y separately,
each with a Ø6 ball at 4,000 rpm and 235/20 mm/min. Zigzag first at
0.45 mm leaving 0.1 mm, then 0.22 mm leaving 0.002 mm. CAMlib used
0.005 mm each for path error and safety margin.

| X direction, first / second pass | Rows | Cut mm | First cut to last cut, fed s | Final sites outside band |
| --- | ---: | ---: | ---: | ---: |
| Chipwise selected face | 23 / 46 | 231 / 462 | 62.95 / 121.91 | 0 |
| CAMlib full raster | 37 / 74 | 652 / 1,345 | 199.20 / 415.56 | 0 |
| CAMlib contact boundary and ramp | 22 / 45 | 220 / 450 | 56.28 / 114.98 | 405 |

The full raster extends the half-width from 5 to 8 mm to reach sloped
contacts. Its intercut rapids added 0.31 / 0.55 s at 3,000 mm/min. The
others had none. CAMlib refused `contain_by = contact` on the exact
face polygon in both directions because entry met stock. A 10° ramp of
at least 1 mm restored both paths. The X approaches and withdrawals cost
36.09 / 36.39 fed seconds outside this window, and Y cost 64.59 / 43.59 s.
The contained rasters had 42 / 88 sharp joins against zero on Chipwise's
tangent returns.

Minimize the lower ball surface over each chord and bracket curved moves
by the chord error. Compare against the design plane plus the vertical
equivalent of normal leave, limited by incoming stock, at 0.1 and 0.05 mm
spacing including the perimeter. On the finer grid the original two-pass
paths met ±0.01 mm on all 40,401 sites in both directions. With contact
containment, 405 of 14,480 sites within 1 mm of the edge exceeded the band
per direction. Residual reached 19.823 µm at (5, −5). The shorter raster
therefore leaves more stock at the edge. The check covers sampled top
heights only. Sidewalls and material between sites remain unverified.
