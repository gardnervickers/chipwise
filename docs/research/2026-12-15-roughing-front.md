# Return plate roughing

The [return plate](../../cam/acceptance/trials/parts/briefs/return-plate.md) has a long channel with a small active front. The Ø6 cutter can move its center only about 3.4 mm across the channel after allowing for stock on both walls. With climb cutting the tool repeatedly cuts across the front and travels back to the other side.

## Planning cost

A profile of one 1,000-pass level attributed 1,698 ms of 2,604 ms inside the pass loop to extracting guides. Each removal already updated a local distance field, but marching squares visited every quad again.

Keep the side of each distance sample in a packed row. Refresh the words overlapping each distance update. A quad can contribute a segment only when at least one corner differs from the first. Enumerate those bits in row order, then evaluate the existing domain, blocked cells, interpolation and ambiguous cases. Rechecking validity matters even when distances stay unchanged. Memory cost is one rounded-up row of bits per grid row.

The local macOS driver compared commit `3b4ebca22` with the packed rows in two runs of old/new/new/old. Each cell below is the mean of two calls to `plan` in milliseconds, excluding STEP, linking by the host and simulation. Other builds were active during the first round. These are development measurements.

| Level | Old, round 1 | Packed, round 1 | Old, round 2 | Packed, round 2 |
| --- | ---: | ---: | ---: | ---: |
| First | 3211 | 1130 | 2971 | 1126 |
| Second | 3316 | 1280 | 2865 | 1025 |
| Third | 3260 | 1260 | 2818 | 1044 |

For reproduction, set `CHIPWISE_CAM_LEVEL_DUMP` to an empty directory while planning. Use the three cutting levels with `adaptive-drv`, link clearance 0.3625 mm and trochoid width 3.75 mm. Compare JSON excluding `ms`. The experiment printed coordinates with 17 places for comparison. All reported paths and metrics matched on the three levels, three U-slots at different scales and orientations, and the three level fixtures in `crates/chipwise-adaptive/tests/fixtures`. The complete return plate roughing operation also matched the saved same-host pre-shortcut motion payload including timings.

## Cutting cost

On the first level roughly 3,980 mm² must be removed. At 0.9 mm² removed per millimeter of travel, that corresponds to about 4.42 m of fully productive travel. This is a reference value. The engagement controller measures incremental swept area, the entry removes some stock, and the path rolls into and out of material. A 0.9 mm radial target does not imply advancing 0.9 mm along the channel per pass.

The first level used about 6.48 m of cuts and 3.04 m of links. Connecting consecutive loaded portions directly across previously cleared stock shortened these to 6.27 m and 2.81 m. However, adjacent planar segments turning more than 90° increased from 12 to 568. Bounding the sharpest turn and trying angled approach and departure segments reduced that count to three but saved only 30 mm of cutting and 52 mm of travel over the original. These experiments were discarded. The count is a geometric screening metric, sensitive to segmentation and distinct from a controller's actual corner speeds.

For future comparisons, measure the complete transition between loaded cuts, including changes of direction where the feed resumes. Keep chronological swept coverage, clearance, cut direction and engagement in the comparison. Report programmed cycle estimates separately from planner runtime.

## Separating depth and width

Reopen the six-operation trial with the wall tip 0.25 mm above the floor, alternating floor rows and two drill groups. Hold feed at 600 mm/min, spindle at 6,000 rpm, wall allowance at 0.30 mm and floor allowance at 0.20 mm. Change only the roughing parameters indicated. The radial setting and stepover were changed together. These are simulation inputs, with no validation of cutting load, workholding or machine suitability.

| Maximum depth | Width | Levels | Roughing | Whole job | Planar turns over 90° |
| --- | --- | ---: | ---: | ---: | ---: |
| 3 mm | 0.9 mm (15%) | 3 | 45:58 | 62:57 | 31 |
| 4.5 mm | 0.9 mm (15%) | 2 | 31:27 | 48:26 | 20 |
| 3 mm | 1.2 mm (20%) | 3 | 35:28 | 52:27 | 14 |
| 4.5 mm | 1.2 mm (20%) | 2 | 24:31 | 41:30 | 10 |

The shorter returns trial had 1,698 turns over 90° across the complete roughing operation. This count uses consecutive displayed cut and link segments at constant height, discarding segments shorter than 0.001 mm and breaking at entries and lifts.

Sample the programmed flat cutter sweeps on a 0.2 mm lattice at model Z7.20 within 4.55 mm of the channel centerline. The narrower width covered 96,507 of 96,507 points at both depths. Both wider runs missed one point near the port at (20.6, 74). Along that radius the remaining stock rose from approximately 0.36 to 0.48 mm. At model Z7.00 the floor finish covered all 103,785 sampled points within 4.95 mm of the centerline excluding the ports in all four runs. These samples do not certify the continuous boundary. Controller blending remained unchecked.
