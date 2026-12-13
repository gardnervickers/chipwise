# Depth-first roughing in drafted pockets

This experiment used the original `depth_first_taper` switch at `955fd066a`.
For the same comparison today, choose **Compare** in Adaptive traversal. The candidate needs one continuous, enclosed,
nested tool-centre domain through the slab. The ordinary schedule handles
terminating pockets, unsupported stock reads, and all refused trials.

The first trial cuts the full slab floor, then climbs the walls using the actual
stock. The second can start from the middle fine level, climb its upper walls,
and continue the remaining lower levels in their original order. Accepted
arrival and cut batches replay from the identical stock prefix. The opt-in keeps
the operation's resolved cutter, feeds, depth and radial limits.

A wall contour may retain certified sectors and use the guided front on the
rest. The wall proof bounds the cutting flute to the permitted one-sided band
on each emitted chord. A separate upper-flute sweep checks axial reach. The
existing chronological audit checks arrivals, the full tool assembly and the
exit. A lower continuation can preserve ordinary cutting sweeps outside the
taper's envelope only when they are identical and in the same order as the
ordinary schedule. Their envelopes include the tool radius, tolerance and
stock sampling error. Changed sweeps and sweeps touching the crop use the
trial limits.

The acceptance comparison checks sampled sections and cropped voxel excess
and maximum thickness at the same part-frame stock resolution. The horizontal
section lattice is requested at half the native pitch, with axial stations at
native pitch. This resolves more detail than the initial contour comparison.
The comparison establishes equivalence at these observations. It provides
no continuous pointwise stock guarantee.

## Wide circular coupon on NixOS

Both programs retained 0.30 mm radial and 0.20 mm floor allowance. The 6 mm
flat end mill resolved 10.5 mm depth and 0.476253 mm width. The wide pocket
is 11 mm deep with a 9 mm floor radius. The second trial qualified. The full
depth-first trial declined.

| Measurement | Ordinary | Depth-first opt-in |
| --- | ---: | ---: |
| Decoded motion, s | 1739.975 | 1415.377 |
| Blended model, s | 772.581 | 636.201 |
| Decoded moves | 38,175 | 31,192 |
| Excess in the pocket crop, mm³ | 261.312 | 259.152 |
| Maximum excess in the crop, mm | 0.477083 | 0.477083 |
| Final remaining stock, mm³ | 25737.688 | 25735.430 |

Both programs released with zero omissions, replay collisions and gouges.
The registered crop spans part X/Y ±14 mm and Z 5–16 mm. The stock and cycle
measurements are from planned and decoded replay on one machine model. No
physical machining was performed.

The unchanged exterior base motion has a pre-existing axial exceedance under
the stricter probe. A witness at part coordinates
`(-21.398, 16.820, 15.805)` is 10.605 mm above the 5.2 mm tip height, against
the resolved 10.5 mm cap. The strict full-depth trial withdrew at that pass.
The selected midpoint retained the same ordered external sweeps under the
ordinary policy, with the exterior witness outside the taper envelope.

The opt-in can plan both alternate orders and the ordinary order, compare
stock, and repeat the accepted audit. A rejected trial therefore adds planning
work without a machining-time benefit. Cropped voxel observations can also
restrict partial stock reuse. Keep the option off for jobs where this planning
cost is undesirable.

The wide and disappearing coupons exercise posted release and unchanged
fallback through the public engine. [Drafted-pocket acceptance tests](../../crates/chipwise/tests/roughing_taper.rs)

```sh
cargo test --profile quick -p chipwise --test roughing_taper
```

## Independent checks

[Posted comparisons and reproduction commands](depth-width/posted-acceptance.md)
cover the two mold depths, other-tool and other-part controls, and localized
stock differences. Both 6 mm mold jobs retained the original 44 cut heights
and posted motion. The measured improvement applies to the wide circular
draft. The unchanged exterior engagement finding is tracked in [#605](https://github.com/gardnervickers/chipwise/issues/605).
