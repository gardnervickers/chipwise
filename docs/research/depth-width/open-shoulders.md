# Roughing adjacent open shoulders

The [bracket](../../../cam/samples/bracket.step) had two shelves selected
in one Adaptive Wavefront operation. Facing preceded it. The job used
2 mm extra stock per side, 1 mm above and below, a 6 mm flat two-flute
tool, 6,000 rpm, 600 mm/min feed, 3 mm maximum stepdown, 1.2 mm stepover,
0.3 mm wall stock and 0.2 mm floor stock. These are experiment inputs.

On `0daba34c2`, an inherited 15% radial limit reduced the requested cut
to at most 0.9 mm. The planner fit rows evenly at each height. The upper
four levels took 36 passes each and the lower three took 13 each. That
accounts for all 183 long strokes.

## Separate width from order

These are elapsed estimates for the shoulder operation in the posted job,
rounded to the nearest second. Count only full-width cutting strokes.
The time includes other cuts and travel within the operation.

| Radial setting | Order | Long strokes | Estimated time |
| --- | --- | ---: | ---: |
| 15% pinned, original behavior | Level first | 183 | 33m 10s |
| 15% pinned | Depth first | 170 | 30m 56s |
| Follow 1.2 mm stepover (20%) | Level first | 138 | 25m 16s |
| Follow 1.2 mm stepover (20%) | Depth first | 128 | 23m 32s |

The width change accounts for 45 strokes at Level first. It also allows
a larger bite. Pin the lower limit to retain it. At 20%, changing order
saves another ten strokes. Compare produced the same decoded motion as
Depth first in this case, with the extra planning work of evaluating both.

The two floor intervals each round up independently. Sharing one descent
lets the narrow side pass the shelf before the shelf is complete. The
sequence becomes 27, 27, 27, 10, **17 back at the shelf**, 10 and 10.
All seven target bands still receive cuts. The largest depth on a long
stroke rose from 2.453 to 2.802 mm. These measurements reconstruct
the preceding flat-tool sweeps across the blank. They exclude the short
transitions and entries.

Simply dropping rows entirely in air left one long stroke taking only
0.073 mm of fresh width. Spacing back from the wall within the requested
limit lets that stroke clear the stock entirely. The next stroke takes
0.800 mm. The planner requires a clear cutting sweep before dropping a
row and plans a new arrival at the first retained row.

At each fixed width, the exported final stock intervals matched across
orders on the normal grid (75,517 intervals). The facing and roughing
prefix also matched at 1.2 mm width on a finer grid with 0.28 mm requested
pitch (196,994 intervals). Changing width itself did change the sampled
surface, with a largest endpoint change of 0.032 mm on the normal grid.
No replay collisions or gouges were reported in these comparisons.
Grid agreement does not establish surface finish or physical machine time.

## Independent cross section

The [stepped coupon](../../../cam/fixtures/coupons/open-steps.step)
opens along a different axis. A 4 mm tool takes a 5.1 mm band followed
by 3.45 mm, with a 3 mm depth limit. At 1.125 mm stepover, Level first
took 58 strokes and Depth first took 49. The first return cut took
0.75 mm of fresh width instead of the original 0.038 mm skim.
At 4 mm maximum stepdown there is no axial rounding loss to recover.

The [posted test](../../../crates/chipwise/tests/roughing_shoulders.rs)
partitions the blank at every cutter edge, checks the depth taken in
sequence and compares the resulting section with the specified staircase.
Run it in the project shell with
`cargo test --locked --profile ci -p chipwise --test roughing_shoulders`.
