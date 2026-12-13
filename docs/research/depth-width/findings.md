# Equal nominal cutting area on two 10 mm pockets

NixOS, Chipwise 231fcdde703a203e6727a2a48c520172a7f46541, quick profile via the shared build wrapper, two Rayon workers. The isolated example `paired.rs` uses the public Engine plan, independent posted replay and release evaluation. Each variant uses a fresh engine. Stock is the STEP bounding box, with 0.2 mm radial and floor allowances, a 6 mm flat cutter and XYZ. The boss fixture has an 8 mm standing island. Full mold roughing exceeded the 55-second planning/replay experiment budget before either result.

| Geometry | Program | Depth × width mm | Cut feed mm/min | Flat layers | Cut / link mm | Modeled total s | Replayed mm³ | mm³ per modeled minute |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| Deep pocket | Auto | 10 × 0.30 | 7124 | 1 | 2671 / 909 | 139.0 | 7610 | 3286 |
| Deep pocket | Calculated shallow | 1 × 3 | 2799 | 10 | 9136 / 3137 | 434.0 | 7618 | 1053 |
| Deep pocket | Calculated deep | 5 × 0.6 | 3008 | 2 | 2810 / 902 | 158.0 | 7617 | 2893 |
| Deep pocket | Fixed shallow | 1 × 3 | 2700 | 10 | 9136 / 3137 | 433.5 | 7618 | 1054 |
| Deep pocket | Fixed deep | 5 × 0.6 | 2700 | 2 | 2810 / 902 | 144.6 | 7617 | 3160 |
| Standing boss | Fixed shallow | 1 × 3 | 2700 | 10 | 8888 / 3785 | 666.8 | 7042 | 634 |
| Standing boss | Fixed deep | 5 × 0.6 | 2700 | 2 | 2855 / 1122 | 221.1 | 7037 | 1910 |

All table rows released with zero replay post blockers. Fixed commands used the same 16,000 RPM and 300/600 mm/min plunge/ramp settings. Total uses the controller blend timing model, which includes links and entry moves. The link and cut distance columns come from planned spans. Neither fixed 1 × 3 / 5 × 0.6 pair is cutting-limit qualified. Both fixed variants had modeled-limit readouts. The deep fixed feed was flagged for thin chips. The shallow width exceeded the 0.90 mm recommendation. The calculator-feed deep 5 × 0.6 variant was also flagged. The automatic pocket choice was unflagged and was the fastest of the tested cases.

The nominal area was 3 mm² in both cases, but the shallow runs removed 0.83 and 0.79 mm³ per cut mm on the empty and boss pockets. The deeper runs removed 2.71 and 2.47. Dividing by achieved axial levels (0.98 and 4.90 mm) gives rough equivalents of 0.85/0.55 mm for the empty pocket and 0.81/0.50 mm for the boss. These equivalents average cuts, ramps and recutting and do not directly measure peak radial width. Fewer layers and shorter paths account for most of the timing gap.

At up to 128 systematically spaced constant-axis, positive-removal moves per path, the pre-contact replay index and 0.25 mm-or-coarser axial rings sampled peaks of 0.98 versus 4.90 mm. Some sampled rings showed full immersion, so the narrow width setting cannot be read as a force or immersion guarantee. Entries, angular metrics and unsampled maxima have limited coverage. Identical final material is not implied by nearly identical replayed volume. The planning heightfields differ locally in the stock left.

Sources: `pocket2.log` and `boss2.log` retain replay, policy and rest outputs. `mold2.log` is the bounded timeout and `first.log` is the original driver with an unequal-area pair and a different time metric. No physical machining was run.

On the fixed empty pocket's decoded clock, positive-removal feeds account for 621.76 → 201.83 s, and the remainder accounts for 95.61 → 29.62 s. The former is 86% of the 485.92 s decoded saving. This clock is separate from the blended controller total used for throughput in the table.

The semantic decoded breakdown attributes 587.0 → 177.5 s to cut, 69.8 → 19.8 s to link, 50.8 → 30.8 s to ramp, and 8.6 → 2.4 s to lead. Rapid is 0.28 s in both. Mean decoded cut feed is 875 → 855 mm/min. Cut distance is 8559.5 → 2528.3 mm over 11780 → 3638 cut segments. The deeper case traversed less path at a slightly lower achieved feed. See `pocket-breakdown.log`.

A narrower equal-area repeat at 2670 mm/min and 15,000 RPM compared requested 2 × 1.5 and 4 × 0.75 mm. It released all four programs without replay holds, but all four retained the modeled-limit readout. It therefore corroborates the traversal effect under different depths, without establishing a common model-qualified operating point.

| Geometry | Actual step height mm | Flat layers | Modeled seconds | Replayed mm³ | mm³/min |
|---|---:|---:|---:|---:|---:|
| 10 mm pocket | 1.96 → 3.27 | 5 → 3 | 226.7 → 170.6 | 7618 → 7615 | 2016 → 2678 |
| 4 mm pocket | 1.90 → 3.80 | 2 → 1 | 43.4 → 29.6 | 972 → 974 | 1345 → 1977 |

The planner redistributes height across the selected number of layers, so actual step height times commanded width is not necessarily equal after planning. The narrower repeat cut 4279.8 → 3050.4 mm and 489.7 → 288.5 mm, respectively, on the decoded clock. See `pocket-controlled.log` and `small-controlled.log`.
