# S6 slice f

`s6-next` commit `3992af3f6f1a9234fae6f76a54febf374da4ca75` is based on `s6-land` at `e18c5c339df98a9e62bd79a83d07439e3f671e0f`. The patch applies on top of the land patch and includes s6e. The scratch `git am` replay reproduced the candidate tree. [Patch](adaptive-flow-next.patch) · [Patch verification](/tmp/s6f/wall-last/am-verification.log)

Final app and replay checks ran from `2026-12-04T20:12:55-05:00` through `2026-12-04T20:27:15-05:00`.

## Planner

S6e advanced the blank-offset inset even when no cut was accepted. On Mold L11, the rail moved roughly 18 mm across the model while nearly all of those offsets produced no cut. The earlier termination test also used the blank outline to estimate the final band after the cut front had lagged behind it. This stranded the right wall on Bracket and the step and lower shoulders on Mold.

The initial rings still follow the blank. At a wall or a stalled blank ring, the next contour comes from the stock actually left. Its joins turn along the part and its terminal advance is based on the remaining width. The wall rail clears a band that fits within 1.25 stepovers. Where the last planned bands need division, the planner looks ahead to space them evenly. Finer climb relief handles shoulder pinches where a normal band would exceed the engagement cap. Each failed relief band can retry a smaller width.

A closed pocket starts at the helix and grows rings until the next ring would reach the wall. The planner then offsets the remaining stock, clips those contours to the pocket, and checks their approach and cut against the cleared footprint and current engagement. It tries an uninterrupted wall rail when the remaining stock is thin enough. A small inward rounding preserves a continuous contour where a square turn exceeds the bound. The chronological proof credits only the interior of earlier cutter sweeps on that same path. Remaining pinches get additional bounded cuts or a stock-left report.

Same-floor gaps of at most 5 mm stay down at feed when the swept link is clear. Lifted transfers use the stock-relative short retract and stay at feed below the certified rapid plane. The experiment uses climb cutting at one programmed cutting feed and leaves the narrow slots for later machining.

The app exported a continuous wall contour at each Manifold pocket shown below. The seam comparison uses the app floor coordinates at posted precision. Narrow remnants that exceed the engagement bound are reported with the stock left on that floor.

| Level | Pocket | Longest wall-shaped cut (mm) | Seam returned to within (mm) |
| --- | --- | ---: | ---: |
| L0 | Main | 139.928 | 0.0000 |
| L2 | Left lobe | 91.465 | 0.0000 |
| L2 | Right lobe | 91.332 | 0.0000 |

## Motion in the app

For each part, the Chipwise paths use the same isolated top roughing job with a 12 mm flat end mill, 4.2 mm stepdown and 1.8 mm stepover. “Short runs” counts contiguous cutting motion under 36 mm. The chronological stock raster also counts short passes that removed material. A lift rises and then returns to a cutting or entry run. Sub-10 mm rapids are individual commanded blocks, including axial moves. Nominal time uses programmed feed and 10 m/min for rapids. Non-cut includes entries. Each experimental app capture used one programmed cut and lead feed of about 5,000 mm/min. [Canonical feed check](/tmp/s6f/wall-last/constant-feed.txt)

Cadars figures come from the earlier study with its own pass grouping and depth scopes (Bracket below Z−1, Mold to Z−12.84 and Manifold to Z−34.5). Its Bracket run includes the counterbore and pocket. Mold and Manifold list the fed portion of non-cut time. The study gives Bracket rapids below 36 mm. Missing cells are unavailable in the reference. [Cadars comparison](../s6-reference/cadars_adaptive_comparison.md)

| Part | Path | Short runs <3D | Short removing passes <3D | Lifts | Rapids <10 mm | Cut (s) | Non-cut (s) | Total (s) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | Default Adaptive | 2525 | 1463 | 367 | 83 | 159.0 | 343.8 | 502.8 |
| Bracket | Land experimental | 52 | 43 | 80 | 12 | 159.0 | 99.5 | 258.5 |
| Bracket | S6e experimental | 128 | 115 | 69 | 38 | 128.7 | 171.6 | 300.3 |
| Bracket | S6f experimental | 67 | 58 | 73 | 58 | 173.6 | 137.9 | 311.5 |
| Bracket | Cadars | 213 | — | 281 | — (190 under 36 mm) | 230 | 193 | 423 |
| Mold | Default Adaptive | 2686 | 1737 | 343 | 100 | 199.3 | 468.4 | 667.6 |
| Mold | Land experimental | 353 | 341 | 243 | 35 | 214.0 | 308.4 | 522.3 |
| Mold | S6e experimental | 56 | 52 | 92 | 61 | 141.0 | 199.3 | 340.4 |
| Mold | S6f experimental | 430 | 410 | 234 | 137 | 239.8 | 336.7 | 576.5 |
| Mold | Cadars | 68 | — | 153 | — | — | — (80 fed) | 388 |
| Manifold | Default Adaptive | 5820 | 4251 | 319 | 108 | 247.0 | 745.6 | 992.5 |
| Manifold | Land experimental | 146 | 146 | 37 | 16 | 595.2 | 282.3 | 877.5 |
| Manifold | S6e experimental | 146 | 144 | 27 | 24 | 547.7 | 280.2 | 827.8 |
| Manifold | S6f experimental | 1415 | 1415 | 42 | 33 | 200.6 | 357.0 | 557.6 |
| Manifold | Cadars | 434 | — | 521 | — | — | — (233 fed) | 634 |

| Part | Fed floor gaps ≤5 mm | Lifts with fed XY | Lateral rapids <10 mm | Lift XY planes, min / max chart Z (mm) |
| --- | ---: | ---: | ---: | ---: |
| Bracket | 18 | 73 | 0 | -15.800 / 2.000 |
| Mold | 258 | 234 | 0 | -6.400 / 2.000 |
| Manifold | 746 | 42 | 0 | -4.800 / 2.000 |

A separate exact-stop estimate prices every canonical linear block on the generic XYZ profile. The exact-stop entry cell is unavailable when the default kernel uses analytic helices. Exact-stop non-cut excludes entries.

| Part | Path | Exact-stop cut (s) | Exact-stop non-cut (s) | Exact-stop entry (s) |
| --- | --- | ---: | ---: | ---: |
| Bracket | Default Adaptive | 717.3 | 692.3 | 1.2 |
| Bracket | Land experimental | 539.1 | 128.7 | 0.0 |
| Bracket | S6e experimental | 445.1 | 213.0 | 0.0 |
| Bracket | S6f experimental | 647.3 | 170.3 | 0.0 |
| Mold | Default Adaptive | 916.6 | 562.1 | — |
| Mold | Land experimental | 977.9 | 313.2 | 142.1 |
| Mold | S6e experimental | 453.1 | 167.5 | 142.1 |
| Mold | S6f experimental | 1,045.7 | 349.1 | 142.1 |
| Manifold | Default Adaptive | 1,332.3 | 868.5 | — |
| Manifold | Land experimental | 2,763.5 | 203.8 | 227.5 |
| Manifold | S6e experimental | 2,641.9 | 198.8 | 227.5 |
| Manifold | S6f experimental | 1,029.6 | 346.5 | 227.5 |

## Reachable residue and slivers

The common 0.094 mm floor raster sums area over the resolved levels. The kernel exclusion subtracts only cells first cleared by over-cap kernel strokes. The same ordered default Adaptive floor chords matched the frozen kernel input on all three parts at 0.00001 mm rounding. [Kernel chord comparison](/tmp/s6-next-evidence/kernel/pinned-floor-chord-match.txt)

The land and s6e rows use their respective reported slot contours. The s6f and kernel rows use the current slot contours. Cadars reported a separate 0.5 mm heightmap volume of 177 mm³ on Bracket, 2,060 mm³ on Mold and 388 mm³ on Manifold. The reference gives neither the kernel exclusion nor a slot partition for those volumes.

| Part | Path | Raw residue (mm²) | After exclusion (mm²) | In slots after exclusion (mm²) | Outside slots after exclusion (mm²) | Reported slot polygons (mm²) |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Bracket | Default Adaptive | 46.195 | 46.195 | 0.000 | 46.195 | — |
| Bracket | Land experimental | 31.772 | 31.772 | 0.000 | 31.772 | 0.000 |
| Bracket | S6e experimental | 696.674 | 696.674 | 0.000 | 696.674 | 0.000 |
| Bracket | S6f experimental | 31.772 | 31.772 | 0.000 | 31.772 | 0.000 |
| Mold | Default Adaptive | 350.271 | 350.271 | 94.210 | 256.061 | — |
| Mold | Land experimental | 1,071.703 | 583.796 | 436.931 | 146.865 | 760.805 |
| Mold | S6e experimental | 4,568.616 | 4,080.709 | 689.098 | 3,391.611 | 1,018.442 |
| Mold | S6f experimental | 1,066.518 | 578.610 | 453.894 | 124.717 | 778.745 |
| Manifold | Default Adaptive | 954.448 | 954.448 | 86.142 | 868.307 | — |
| Manifold | Land experimental | 1,212.003 | 841.175 | 502.242 | 338.933 | 877.196 |
| Manifold | S6e experimental | 1,210.992 | 840.164 | 502.242 | 337.922 | 877.196 |
| Manifold | S6f experimental | 1,042.321 | 671.493 | 502.242 | 169.251 | 877.196 |

The wall-only candidate was measured before switching pocket geometry. [Wall-only residue gate](/tmp/s6f/open-recovery/fixed-slot-gate.md)

Area in mm² after the kernel exclusion. Every path uses the same slot mask from the land plan. The literal gate compares total area. The slot-separated gate compares area outside the mask. Each decision requires the candidate to be at or below both land and kernel.

| Part | Path | Total | In land slots | Outside land slots |
| --- | --- | ---: | ---: | ---: |
| Bracket | Kernel | 46.195 | 0.000 | 46.195 |
| Bracket | Land | 31.772 | 0.000 | 31.772 |
| Bracket | S6e | 696.674 | 0.000 | 696.674 |
| Bracket | Candidate | 31.772 | 0.000 | 31.772 |
| Mold | Kernel | 350.271 | 77.098 | 273.173 |
| Mold | Land | 583.796 | 436.931 | 146.865 |
| Mold | S6e | 4,080.709 | 436.931 | 3,643.778 |
| Mold | Candidate | 578.610 | 436.931 | 141.680 |
| Manifold | Kernel | 954.448 | 86.142 | 868.307 |
| Manifold | Land | 841.175 | 502.242 | 338.933 |
| Manifold | S6e | 840.164 | 502.242 | 337.922 |
| Manifold | Candidate | 671.493 | 502.242 | 169.251 |

| Part | Literal total gate | Total Δ vs land | Total Δ vs kernel | Slot-separated gate | Outside Δ vs land | Outside Δ vs kernel |
| --- | --- | ---: | ---: | --- | ---: | ---: |
| Bracket | Pass | +0.000 | -14.423 | Pass | +0.000 | -14.423 |
| Mold | Fail | -5.186 | +228.340 | Pass | -5.186 | -131.493 |
| Manifold | Pass | -169.682 | -282.955 | Pass | -169.682 | -699.056 |

The floor observer counts reachable four-connected components that cannot fit a disc of diameter R/4. Sliver area is their combined area before kernel exclusion. The Cadars reference has no matching measurement.

| Part | Path | Slivers | Sliver area (mm²) |
| --- | --- | ---: | ---: |
| Bracket | Default Adaptive | 0 | 0.000 |
| Bracket | Land experimental | 3 | 31.772 |
| Bracket | S6e experimental | 5 | 7.295 |
| Bracket | S6f experimental | 3 | 31.772 |
| Bracket | Cadars | — | — |
| Mold | Default Adaptive | 199 | 37.160 |
| Mold | Land experimental | 86 | 27.220 |
| Mold | S6e experimental | 89 | 5.572 |
| Mold | S6f experimental | 131 | 22.034 |
| Mold | Cadars | — | — |
| Manifold | Default Adaptive | 125 | 176.713 |
| Manifold | Land experimental | 444 | 25.901 |
| Manifold | S6e experimental | 463 | 24.891 |
| Manifold | S6f experimental | 256 | 135.677 |
| Manifold | Cadars | — | — |

The inherited slot-separated gate uses the frozen land slot contours for every path. Mold’s four reserved slot floors alone contribute 436.931 mm² after exclusion, above the kernel’s entire 350.271 mm². The L15 centre corridor is 0.048 mm wide and disappears under the existing 0.032 mm inset on each side. Its remaining 113.748 mm² is outside the land slots. The total-residue result therefore remains a separate failure against the kernel while those slot and clearance rules apply.

Manifold’s nominal cutting time fell from 547.7 s in s6e to 200.6 s. Non-cut time including entries rose from 280.2 s to 357.0 s. The sliver count fell from 444 on land to 256, while sliver area rose from 25.901 to 135.677 mm². Its short removing passes rose from 146 to 1,415. The bounded relief cuts and their transfers account for much of that tradeoff. Bracket’s short removing passes fell from 115 in s6e to 58, compared with 43 on land.

The app publishes typed stock-left regions by floor. The table gives polygon areas and counts.

| Reported gap | Bracket count / mm² | Mold count / mm² | Manifold count / mm² |
| --- | ---: | ---: | ---: |
| `bounded_open_front_residue` | 7 / 45.200 | 6 / 10.521 | 10 / 27.880 |
| `bounded_pocket_front_stalled` | 0 / 0.000 | 11 / 6.715 | 11 / 226.730 |
| `centre_clearance_margin` | 7 / 83.384 | 23 / 385.993 | 25 / 180.887 |
| `engagement_limited_slot` | 0 / 0.000 | 7 / 778.745 | 4 / 877.196 |
| `no_certified_arrival` | 0 / 0.000 | 0 / 0.000 | 0 / 0.000 |
| `no_legal_helix_in_centre_domain` | 0 / 0.000 | 1 / 0.609 | 0 / 0.000 |
| `outside_tool_reach` | 4 / 1,146.634 | 17 / 361.809 | 68 / 343.125 |

The independent raster estimates engagement on floor cuts and has finite spatial and angular resolution.

| Part | Main level | Aim (°) | Main level p50 (°) | Main level p95 (°) | All-level peak (°) | All floor cut distance above 1.25× (%) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | L0 | 45.573 | 42.0 | 46.0 | 55.5 | 0.0000 |
| Mold | L11 | 45.573 | 38.0 | 47.5 | 57.0 | 0.0004 |
| Manifold | L2 | 45.573 | 36.5 | 51.5 | 60.0 | 0.0205 |

Bracket had no above-cap floor samples. [Raster receipt](/tmp/s6f/wall-last/bracket/overcap.json)

Mold had 1 above-cap raster strokes over 0.088 mm. The raster peak was 57.0° against its 56.966° cap. [Stroke coordinates and angles](/tmp/s6f/wall-last/mold/overcap.json)

Manifold had 47 above-cap raster strokes over 3.400 mm. The raster peak was 60.0° against its 56.966° cap. [Stroke coordinates and angles](/tmp/s6f/wall-last/manifold/overcap.json)

## Verification

All app runs below completed the prepared-native audit. The Bracket replay used the digest-checked Run 49 camcheck pin. Mold and Manifold used the digest-checked production pin and the unchanged S6 flow acceptance wrapper. The pin represents fed axial withdrawals as fed links and reconstructs its own feeds. The motion table and real post use the feeds recorded by the app.

| Part | Pinned replay | Levels | Posted / exported cut chords | Wrong-direction distance (mm) | Engaged link distance (mm) | Raw entry diagnostics |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Bracket | [Pass](/tmp/s6f/wall-last/bracket/accept/pin.log) | 7 | 14,385 / 14,385 | 0.000 | 0.000 | 0 |
| Mold | [Pass](/tmp/s6f/wall-last/mold/accept/flow-acceptance.json) | 18 | 24,932 / 24,932 | 0.000 | 0.000 | 0 |
| Manifold | [Pass](/tmp/s6f/wall-last/manifold/accept/flow-acceptance.json) | 12 | 28,909 / 28,909 | 0.000 | 0.000 | 0 |

The scratch LinuxCNC TCP test called the same lowering and strict post while bypassing only the experimental preview export gate. It checked that every posted lateral rapid cleared work Z10 and counted fed lateral blocks between Z0 and Z10. The post floor uses the operation’s Clearance Z setting with a setup minimum. Transfers below the rapid floor use feed.

| Part | Decoded blocks | Lateral rapids ≥Z10 | Fed lateral blocks between Z0 and Z10 | Max tip error (mm) | Receipt |
| --- | ---: | ---: | ---: | ---: | ---: |
| Bracket | 14781 | 0 | 34 | 0.000071 | [Readback](/tmp/s6f/wall-last/bracket/strict-post/strict-post-result.json) |
| Mold | 34914 | 0 | 131 | 0.000085 | [Readback](/tmp/s6f/wall-last/mold/strict-post/strict-post-result.json) |
| Manifold | 38022 | 0 | 33 | 0.000081 | [Readback](/tmp/s6f/wall-last/manifold/strict-post/strict-post-result.json) |

The post retained its standard controller-managed M6 and measured gauge-length/travel warnings for these jobs.

Focused prepared-native workbench API check. [Test log](/tmp/s6f/wall-last/api.log)

## Toolpaths by level

- [Bracket L0](adaptive-flow-next-bracket-l0.png)
- [Mold L11](adaptive-flow-next-mold-l11.png)
- [Manifold L0](adaptive-flow-next-manifold-l0.png)
- [Manifold L2](adaptive-flow-next-manifold-l2.png)

