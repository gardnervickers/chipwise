# Bulk-seed trials for Adaptive mold roughing

A bulk seed cuts a deep interior first, then runs every original roughing
level against its successor stock. It uses the configured stepdown and
engagement limits, the ordinary prepared-motion audit, and a stock proof
of the seed's centre domain. The centre proof leaves the pocket perimeter
as an obligation for the ordinary passes. None of the direct variants
qualified for release into the planner.

The NixOS runs used two Rayon workers, the quick build profile, the
unscoped sample mold and the bundled 6 mm flat end mill. The stock had a
2 mm XY margin and a 1 mm Z margin per face. Results are decoded posted
motion and final replay excess cells at approximately 0.445 × 0.444 ×
0.440 mm. Recorded stock and release checks reported zero gouges,
collisions, omissions and holds. Controller corner blending remained
unchecked. The runs establish software behavior on the sample.

| Direct research variant | 6 mm stepdown decoded seconds | Calculated stepdown decoded seconds | Added / removed local cells, 6 mm | Added / removed local cells, calculated |
|---|---:|---:|---:|---:|
| Level first | 5,470.511 | 4,198.882 | | |
| Interior seed, ordinary live continuation | 5,160.567 | 2,844.477 | 0 / 6 | 28 / 17 |
| Original slab discovery with local live refresh | 5,159.897 | 2,839.398 | 0 / 6 | 38 / 13 |
| A programmed radial cut retained at the wall | 5,203.013 | 3,029.245 | 3 / 6 | 25 / 10 |
| Nominal wall passes retained | 5,671.336 | 4,366.673 | 0 / 0 | 0 / 0 |
| Independently clear internal shortcuts | | 4,200.149 | | 0 / 0 |

The first two designs reached slab 41 in both settings and slab 18 with
the calculated stepdown. They left new material in reachable corners on
the calculated setting. For the second design, 19 added centres lie
more than 0.1 mm inside the analytic cutter's attainable envelope at a
preceding posted tip level. The reach calculation uses the STEP's four
corner cones, their 8° draft and 4 mm radius at Z35, and the radial
allowance. The 6 mm stepdown reduced local excess by 0.523 mm³ in both
designs. The whole ray hashes differed from level first, and those runs
did not establish unchanged exterior stock or ordered exterior sweeps.

Retaining a full programmed radial cut reduced the new reachable stock.
An analytic check including the R2 floor blend still found seven added
calculated-setting centres more than 0.1 mm inside cutter reach. The
coarse sample can amplify small changes. The level-first nominal sweeps
reach those 25 added centres by only 0.004–0.065 mm, so registration
alone cannot establish the continuous stock-distance difference.

A wider reserve with two stock sampling errors caused earlier arrivals
to refuse in both calculated slabs. Its 6 mm trial proved the two
deepest full wall targets in slab 41, then left the original Z−11.943
target unresolved. This was independent of the guide's standing-stock
filter. Axial subdivision of the earlier slab 41 witness had also left
an unresolved near-floor leaf at the same XY location. Point reads
reported occupied stock at the stalled column. The strict target proof
therefore stayed in place.

Retaining nominal wall passes matched the whole native ray intervals
of level first in both cases. No complete nominal pass proved air.
The calculated diagnostic found 9,725 clear nominal chords across 24
seeded levels, with 157 in leading prefixes. An internal shortcut
required clearance for the omitted cutting run and replacement floor
link. The driver retained 718 audited links across 15 levels and used
the nominal drive on nine refused levels. This recovered 166.524
decoded seconds against nominal retention, but remained 1.267 s slower
than level first. The estimated controller time was 3,184.591 s versus
3,067.959 s for level first. Full original shell clearance stayed
unresolved.

The source of the first two experiments is archived as standalone
patches against `aee85eaea`. They are research records.

## Optional Compare fallback

A temporary Compare-only variant tried the second seed design after
the regular Compare proposals declined. It offered the seed and all
ordinary levels from the same input stock, checked the exit move, and
kept the existing time, ordered exterior sweep, and no-worse local
stock guards. Level first and Depth first did not use this branch.

On the explicit 6 mm mold, slab 18 declined in the ordinary remainder.
The staged slab 41 seed predicted 75.316 s of motion versus 141.681 s
for the standard slab. Its ordered removing sweeps outside the Compare
crop matched exactly. The relative material guard found seven patches
totalling 0.409525 mm² outside the 0.1 mm grown reference at chart
Z−12.448352. Compare withdrew the seed and replayed the standard
slab. This rules out accepting the measured speedup under the current
stock criteria.

The released program matched the 104,057-line level-first program
byte for byte, including 5,470.511 decoded seconds. All native ray
intervals and the crop stock report also matched. No holds, collisions,
gouges or omissions were recorded. The optional experiment remains
outside the planner.
