# S5 run 42 · Upstream timing at the Mold pinches

**L11 supports an earlier wide-end trial. L12 limits its scope.** On the shared L11 mask the kernel first cuts at 42.06% of level cut length. Wavefront first cuts at 87.20%, Tracker Auto at 91.80%. The measured stock neck is still 12.375 mm at all three first cuts. Wavefront reduces it to 9.141 mm by its last nearby pass, and the tracker to 11.250 mm. On the shared L12 mask, the 9.750 mm neck persists through the last nearby pass in every mode. The L12 access and load stops there therefore have no measured narrowing to explain them.

## Inputs and matching

The fixed masks are the Run 41 Mold L11 retirement component (402.337 mm²) and the Mold L12 first pre-bite component (279.510 mm²). Both are single R/64 connected components at the supplied snapshots. The chronological comparison follows the frozen production kernel sweeps and the after-path for each planner.

| Planner | Flags and prefix |
| --- | --- |
| Wavefront default | `--fronts wavefront`. Default flags, including bites and link choice off. Frozen Run 39c tape and matching earlier floors. |
| Wavefront opt-in | `--fronts wavefront`, `S5_BITES=1 S5_LINK_CHOICE=1`. Frozen Run 39c tape and matching earlier floors. |
| Tracker Auto | 05f3081f, `S5_LEVEL_TRACK=1 S5_LEVEL_FAMILY=auto S5_LEVEL_BRIDGES=1 S5_LINK_CHOICE=1`. Both geometry and cause tracing enabled, following the Box replay script. L11 and L12 were freshly planned in order, from the archived Run 39b `dc7c9a57` tracker L0–L10 prefix and posted model. L12 sees the newly emitted L11. |

The spike source is identical between the Wavefront Run 39c archive and HEAD a43acbe8. The tracker result is conditioned on the older archived Auto prefix because planning was limited to L11 and L12. The scratch adapter only restores earlier sweeps and incoming pose. The detached tracker worktree at 05f3081f remained read-only.

I replayed true-radius floor capsules on the fixed 0.09375 mm R/64 centres. A kernel stroke is a contiguous floor cut that first removes one or more fixed-mask cells on the kernel tape. A cell contributes to the shortfall if the kernel clears it and the subject tape leaves it. For each such cell I matched the last emitted floor pass whose cutter capsule came within one stepover (1.799996 mm). Each stroke's ledger records the latest matching pass first, secondary matches and their cell areas, cut-length clock, and any ground with no near pass. Leads, rapids and link motion do not count as a nearby cutting pass.

The cause is the native stop of the matching final residue component when available. Otherwise I use a spatially matched tracker pass end, a nearby retirement trace, or report the missing evidence. A recorded component stop can be later than its last successful cut. The tracker had matched terminal records for 53 of 64 L11 and one of two L12 removing tracker logs. None of those matched terminal ends supplied the last nearby pass for the kernel-only ground. The primary causes below are therefore retained component or retirement reasons. In particular, a cleared-bank end elsewhere on the level does not attribute a patch to that cause. Mixed clearance/minimum-removal stops are reported together because the native reason does not distinguish the checks. Ordering is evaluated separately as a geometric screen.

## 1 · Where the last pass stopped short

The kernel clears 258.047 mm² in the L11 fixed mask in 220 contributing strokes, and 86.045 mm² in L12 in 107 strokes. Each shortfall cell appears once in the table. The no-near column is a subset of the shortfall, independent of whether a component-level reason was retained. All figures are mm².

| Mask | Planner | Kernel-only | Load | Climb | Legal area | Access | Cleared bank | Level choice | Ordering | Other | No nearby floor pass |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| L11 | Wavefront default | 140.801 | 0 | 0 | 0 | 140.414 | 0 | 0 | 0 | 0.387 | 72.624 |
| L11 | Wavefront opt-in | 140.801 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 140.801 | 72.624 |
| L11 | Tracker Auto | 182.971 | 0 | 0 | 0 | 182.347 | 0 | 0.009 | 0 | 0.615 | 109.020 |
| L12 | Wavefront default | 86.045 | 0 | 0 | 0 | 42.855 | 0 | 0 | 0 | 43.189 | 27.360 |
| L12 | Wavefront opt-in | 68.089 | 35.341 | 0 | 0 | 0 | 0 | 0 | 0 | 32.748 | 13.711 |
| L12 | Tracker Auto | 86.045 | 0 | 0 | 0 | 42.855 | 0 | 0 | 0 | 43.189 | 29.549 |

On L11, the opt-in tape misses the same cells and reaches the same entry and neck measurements as the default tape. Its terminal label is “bite leftover without a certified removing stroke” on 140.414 mm². The independent cause within that label is unresolved. On L12, default and Auto share the same fixed-mask access and mixed clearance/minimum-removal stops. Opt-in cuts 17.956 mm² and the remaining component stops change to above-normal load and the sustained-removal threshold. On L11 Auto, the 0.615 mm² of other consists of raster resolution, unretained stop receipts, no nearby pass, exhausted pocket search and the sustained-removal threshold.

For example, kernel L11 chords 5046–5069 clear 7.058 mm² missed by all three tapes. Wavefront default's one-way offset at chords 20953–21040 ends at 99.09% and is the last nearby pass for 6.987 mm² of that stroke. The tracker one-way offset at 18881–18890 ends at 94.38% and is the last nearby pass for 3.217 mm². Both areas carry the native access stop. On L12, kernel chords 4161–4169 clear 3.480 mm² missed by default and Auto. The matching default pass ends at 98.49% and the Auto pass at 98.72%. Both carry the mixed clearance/minimum-removal label.

[All L11 stroke matches](/private/tmp/s5-run42/results/l11-fixed) · [All L12 stroke matches](/private/tmp/s5-run42/results/l12-fixed)

![L11 fixed-mask matches](mold-l11-fixed-upstream.png)

![L12 fixed-mask matches](mold-l12-fixed-upstream.png)

## 2 · Ordering and gap width

The entry clock is cumulative planar floor cut length at the first target-cell contact, divided by total floor cut length of that level. It interpolates the contact along the first cutting chord. “Never” means no cut touched a fixed-mask cell. A near pass can still occur. The width is the bottleneck stock-disc diameter along the widest four-connected path between the widest surviving sites in the mask's two inner longitudinal bands (15–35% and 65–85% on its principal axis). I compute it from a distance transform on the live stock at that instant, within the mask's box plus R/2. This excludes tiny terminal tips from controlling the neck. It measures a **stock ligament**, so successful entry also requires actual tool-centre access and engagement certification. The comparison screen uses differences greater than two R/64 cells (0.188 mm).

| Mask and planner | First cut, % of floor cut length | Neck at first cut, mm | First nearby pass starts, % | Last nearby pass ends, % | Neck after last nearby pass, mm |
| --- | ---: | ---: | ---: | ---: | ---: |
| L11 · Kernel | 42.06 | 12.375 | — | — | — |
| L11 · Wavefront default | 87.20 | 12.375 | 88.25 | 100.00 | 9.141 |
| L11 · Wavefront opt-in | 87.20 | 12.375 | 88.25 | 100.00 | 9.141 |
| L11 · Tracker Auto | 91.80 | 12.375 | 89.79 | 99.81 | 11.250 |
| L12 · Kernel | 87.17 | 9.750 | — | — | — |
| L12 · Wavefront default | Never | — | 86.87 | 98.49 | 9.750 |
| L12 · Wavefront opt-in | 89.38 | 9.750 | 85.95 | 98.51 | 9.750 |
| L12 · Tracker Auto | Never | — | 86.57 | 98.72 | 9.750 |

The near clock applies to the eventually missed kernel ground, so the first nearby pass can follow the first cut elsewhere on the mask. At the kernel's first-cut fraction, all subject tapes still show the same 12.375 mm L11 neck or 9.750 mm L12 neck. This leaves an earlier opportunity on L11. It also shows that first entry can remain wide even on the later tape.

## 3 · What Tracker Auto leaves

| Level | Reachable leftover | Components | Largest component, area / centroid | Second component, area / centroid | Leftover in Run 41 mask |
| --- | ---: | ---: | --- | --- | ---: |
| L11 | 399.129 mm² | 61 | 325.600 mm² · (50.51, 40.61) | 53.859 mm² · (87.00, 20.01) | 325.749 mm² |
| L12 | 213.680 mm² | 11 | 106.436 mm² · (51.48, 33.19) | 106.409 mm² · (51.07, 50.38) | 208.670 mm² |

The largest L11 component sits entirely in the fixed mask. The second is elsewhere on the level. The two L12 components overlap the fixed mask by 103.104 and 105.565 mm², respectively, with small extensions outside it. The shared L12 mask thus resolves into two distinct reachable leftovers. The archived planning gap on L11 was 327.041 mm². The finer reachable replay assigns 325.600 mm² to its largest connected component.

| Tracker native component | Kernel-only area | Kernel strokes | Retained stop | No nearby floor pass |
| --- | ---: | ---: | --- | ---: |
| L11 largest | 182.347 mm² | 186 | Access · no certified approach | 108.940 mm² |
| L11 second | 26.420 mm² | 20 | Climb · material intercepted on the left | 26.420 mm² |
| L12 largest | 46.521 mm² | 71 | Other · wall clearance or minimum removal | 13.693 mm² |
| L12 second | 43.699 mm² | 46 | Access · no certified approach | 15.855 mm² |

| Tracker native component | Kernel first cut, % / neck mm | Tracker first cut | Tracker first nearby pass, % | Tracker last nearby pass, % / neck after, mm |
| --- | --- | --- | ---: | --- |
| L11 largest | 73.42 / 12.375 | Never | 91.19 | 99.81 / 12.117 |
| L11 second | 98.08 / 0.750 | Never | — | — |
| L12 largest | 83.94 / 10.500 | Never | 89.72 | 98.72 / 6.938 |
| L12 second | 94.81 / 7.875 | Never | 86.18 | 89.02 / 7.875 |

The trackers’ L12 largest component narrows by 3.562 mm across the nearby cuts. Its reason combines wall clearance and removal, so the width change is a timing lead rather than a confirmed access failure. The L12 second component has an access failure at the same neck the kernel later enters successfully. The L11 second component retains an explicit climb failure and no nearby successful cut.

[Tracker component and cut-length ledger](/private/tmp/s5-run42/summary.json) · [L11 native component matches](/private/tmp/s5-run42/results) · [L12 native component matches](/private/tmp/s5-run42/results)

![L11 tracker-native leftovers](mold-l11-tracker-upstream.png)

![L12 tracker-native leftovers](mold-l12-tracker-upstream.png)

## Rule verdict

A wide-end-first trial is most plausible on **L11**. The kernel enters the shared mask roughly 45 cut-length percentage points before Wavefront and 50 before Auto. Their later cuts narrow the stock neck, and the dominant recorded stop is access. On **L12**, the shared mask's neck stays unchanged. Load and minimum removal also account for all 68.089 mm² of the enabled wavefront's shortfall. Earlier sequencing alone has no measured width mechanism there.

| Planner | L11 area to target in an earlier-order trial | L12 area |
| --- | --- | --- |
| Wavefront default | **67.790 mm²** with access evidence and an actual nearby pass in the narrowing component. The whole access-labelled cohort is 140.414 mm². | **0 mm²** supported by narrowing. |
| Wavefront opt-in | **67.790 mm²** is the same geometric and default-access reference cohort. Its own retained bite label leaves the reason unresolved. | **0 mm²** supported by narrowing. |
| Tracker Auto | **73.406 mm²** with nearby cuts and access evidence in the largest component. The whole access cohort is 182.347 mm². Its own neck shrinks only 0.258 mm, so this is a weaker width case than Wavefront. | **0 mm²** with both a narrowing signal and an access stop. The **46.521 mm²** lower component is a separate diagnostic candidate with a 3.562 mm neck loss and an ambiguous terminal guard. |

These areas bound the first follow-up targets. Recoverable area would require a trial that actually chooses the earlier pass and certifies its entry, climb and engagement. Run 42 measures timing and geometry only.

The targeted jobs ran serially under `nice -n 15`, Cargo with four build jobs, four test threads and one Rayon thread. No sample/coupon matrix or parity run took place. The only worktree additions are this report, four PNGs and `upstream42.DONE`. Production and planner sources were left unchanged.
