# Adaptive Wavefront width on the locating plate

The test uses the [locating plate](plate.step) with no side or bottom
stock and 1 mm over the deck. A single +Z setup has a 6 mm flat end mill
(22 mm flute length, 28 mm stickout), 0.2 mm wall and floor stock to
leave, and no workholding. It uses the bundled generic mill and
aluminium settings. The operation starts in the full blank without
facing. The width comparison therefore includes its stock-entry and
shelf transitions. The timings describe this research setup.

## What each setting changes

- **Stepover** limits the nominal radial spacing of the advancing
  cutter path. **Radial engagement** sets the allowed angle on the
  leading cutter semicircle. For a flat end mill, converting the cap
  to its equivalent straight-wall width gives diameter × fraction,
  so a 6 mm cutter at 10% or 15% has a 0.6 or 0.9 mm cap. Guided clearing
  uses the smaller of authored or calculated stepover and this width.
  [Guided front](../../../crates/chipwise-roughing-adapter/src/level/plan.rs)
- A cap also affects the cutting recommendation and some stock-arrival
  decisions. Equal guided widths only imply the same width input to the
  guided front. Entry and linking can differ. Changing stepover can
  change the calculated axial depth, rpm and feed as well as the
  radial spacing. [Cut parameter resolution](../../../crates/chipwise-cam/src/job.rs)
  [Arrival checks](../../../crates/chipwise-roughing-adapter/src/native/drive.rs)
- Adaptive cuts climb. It refuses a conventional direction request.
  In replay, signed angle bands can show which side of forward travel
  holds the stock. For the right-hand spindle, right-side contact
  agrees with the climb orientation. This test counts a predominant
  side when it has at least 90% of the resolved axial × angular ring
  integral. Ramps and cut moves have separate statistics.
  [Adaptive input](../../../crates/chipwise-roughing-adapter/src/native/inputs.rs)
  [Contact bands](../../../crates/chipwise-stockview/src/engagement.rs)

## Posted results

Runs use NixOS, Ryzen 9 5950X, two Rayon workers and the `quick` profile
at `f41b927b7`. Planning elapsed is a shared-host observation from a
fresh engine per row. Motion is the decoded program duration.
Controller-model time is a separate estimate from the same program.
The stock grid is approximately 0.34 mm. Stock witnesses throughout the
blank use the chronological posted replay.

| Settings | Guided width, mm | Calculated maximum stepdown, mm | Plan, s | Decoded, s | Controller model, s | Stock left, mm³ |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Calculated, 15% cap | 0.476 | 10.500 | 25.29 | 1,406.1 | 1,022.9 | 74,714.94 |
| 10% cap, 0.6 mm step | 0.600 | 1.390 | 35.06 | 3,476.8 | 2,518.7 | 74,718.58 |
| 15% cap, 0.6 mm step | 0.600 | 1.390 | 36.57 | 3,470.8 | 2,520.0 | 74,712.56 |
| 10% cap, 0.9 mm step | 0.600 | 1.302 | 43.09 | 3,478.5 | 2,520.0 | 74,718.58 |
| 15% cap, 0.9 mm step | 0.900 | 1.302 | 22.39 | 2,412.2 | 1,749.3 | 74,708.21 |

The two 0.6 mm recipes resolved the same 1.389884 mm max stepdown,
4,989.8 mm/min feed and 24,000 rpm. Their programs and stock-ray
intervals differ. Their decoded times are within 0.2% and remaining
stock differs by 6.03 mm³. The wider stepover than calculated produced
12 planar cut levels versus five. The lower axial depth dominates
the stepover increase in this comparison.

At a 15% cap, 0.9 mm took 30.5% less decoded time than 0.6 mm,
with 4,190.2 mm/min feed and a slightly lower calculated stepdown.
At 0.9 mm stepover, raising the cap from 10% to 15% widened the
guided cut without changing the resolved depth, rpm or feed. It
lowered decoded time by 30.7%. At 10%, 0.6 and 0.9 mm stepover
produced identical final stock-ray intervals, lengths by cut level,
and move counts despite changing the calculated settings.

The calculated recipe remains the fastest and
clears the same stock witnesses. Keep the calculated settings as
the baseline for this roughing operation.

With 15% and 0.9 mm, **Depth first** and **Level first** produced
byte-identical programs, the same stock-ray intervals, and identical
decoded motion, gaps and sampled engagement. The instrumented run
reported no taper trial. The part has vertical walls and discrete
shelves. The depth-first implementation looks for continuously
nested taper refinements before it tries a different sequence. The
depth-first run used detailed tracing, so its elapsed planning time
is excluded from the mode comparison.
[Traversal eligibility](../../../crates/chipwise-roughing-adapter/src/native/taper.rs)

The cases removed the keyway, open edge
relief and shelf at the named stock witnesses. They retained the boss,
deck, top skin and the sampled undersize mounting hole outside the
tool's reach. They also retained material at the measured throat
witness, [20, 29, 7], between the boss and the pocket wall. This
cross-section has 7 mm nominal width before leaving wall allowance.
Inspect residual stock feature by feature before sizing the rest tool.
The maximum whole-setup sampled excess of 3.391 mm includes intended
rough residual. All programs released with a complete stock chain and no
sampled gouges, collisions or omissions. The calculated and several
override replays report unchecked controller corner blending.

Replay samples resolved full-ring engagement on removing lines, with
36 angular samples, roughly 0.34 mm axial spacing and up to 1 mm
between path probes. Equivalent straight-wall immersion is a contact
summary. Helix entries and two-sided stock contact can produce values
well above the guided width. Sampled contact does not establish
physical load or an upper bound along the whole posted path.

| Settings | Cut width p95, mm | Cut axial p95, mm | Cut axial × angle p95, mm rad | Resolved engaged Cut, s | Predominantly right, s |
| --- | ---: | ---: | ---: | ---: | ---: |
| Calculated | 0.538 | 5.800 | 3.401 | 886.73 | 886.00 |
| 10%, 0.6 mm | 0.702 | 1.160 | 0.791 | 2,302.20 | 2,299.62 |
| 15%, 0.6 mm | 0.712 | 1.160 | 0.788 | 2,301.97 | 2,299.24 |
| 10%, 0.9 mm | 0.702 | 1.160 | 0.791 | 2,302.73 | 2,300.15 |
| 15%, 0.9 mm | 1.053 | 1.160 | 0.981 | 1,598.91 | 1,597.52 |

The grouping covers the resolved engaged Cut samples. The removing
Cut observations treated as unresolved total 86, 208, 201, 208 and 113 s
respectively. The samples support predominant climb contact on
ordinary cuts. The calculated plan contacts about five times the
axial depth at the 95th percentile and has about 3.5 to 4.3 times
the axial × angular contact. Its shorter cutting time comes with
more simultaneous flute engagement. Ramp p95 angle was 360° in each
case, reflecting circumferential material during entry.

## Holding the cut settings

With both widths at 0.6 mm and a fixed maximum stepdown of 3 mm,
3,000 mm/min, and 21,000 rpm, the change from 10% to 15% resolved
the same cutting rates and kept the same axial × angle p95
of 1.977 mm rad. Decoded times were 1,512.5 and 1,509.3 s.
Final stock differed by 4.32 mm³. Both released with complete replay
and no sampled gouges, collisions or omissions. Both cleared the
additional deep bowl witness [44, 29, 7], with the left throat still
occupied.

The held settings at 10% added 106.4 s of decoded time over the
calculated recipe while reducing axial contact p95 from 5.800 to
3.000 mm and axial × angle p95 from 3.401 to 1.977 mm rad. The held
recipes had sampled leading-angle p95s of 40.47° and 40.78°.
Both showed an estimated 99.22° peak at the keyway's rounded end
near part point [66.576, 14.000, 13.200]. Use the cap as a planning
input and read the posted entry and corner contact separately.

## Reproduce

In a scratch checkout of the measured revision, place this folder under
`docs/research/prismatic`. Generate the Rust harness using the existing
[posted traversal driver](../depth-width/roughing_depth_order.rs).

```sh
d="$PWD/docs/research/prismatic"
python3 "$d/width_driver.py" crates/chipwise/tests/plate_width.rs
export CW_PLATE_STEP="$d/plate.step"
export CW_WIDTH_OUTPUT="$(mktemp -d)"
nix develop -c bash "$d/width_matrix.sh"
```

The [matrix](width_matrix.sh) writes complete machine-readable audit
and engagement lines to per-case logs. On shared NixOS,
`CHIPWISE_BUILD_SLOT=2 ../bin/chipwise-build bash "$d/width_matrix.sh"`
uses the normal dedicated build slot. The arguments `matrix` and
`held-cut-settings` run the recommendation matrix and the fixed cut
settings comparison. The STEP SHA-256 is
`941a318b58c32474039a1d6e77e0b921db3aae061e9a011bbe628d3abd47ddb1`.
