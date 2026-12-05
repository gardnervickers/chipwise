# S6 next slice

`s6-next` commit `0c19e29cb731a75aa230cf7592ac7101d027495d` is based on `s6-land` at `e18c5c339df98a9e62bd79a83d07439e3f671e0f`. The next patch applies on top of the land patch. The scratch `git am` replay reproduced the candidate tree. [Patch](adaptive-flow-next.patch) · [Patch verification](/tmp/s6-next-am-verification.log)

Final app and replay checks ran from `2026-12-04T19:14:39-05:00` through `2026-12-04T19:29:19-05:00`.

## Planner and links

Open roughing advances inward on fixed offsets of the original blank. Normal band spacing uses the smaller of programmed stepover and the width at 95% of the engagement-angle aim. The planner clips each ring to the legal centre domain, retains the stock winding for climb cutting and splits overloaded or long air spans. It checks starts against chronological stock and rechecks simplified chords for climb and engagement. Near the terminal wall it looks ahead up to three bands to divide the remaining width evenly. The in-stock offsets defer a near-wall strip only when it fits with the nominal band in one finishing pass, up to a quarter of the cutter radius. An unsplittable terminal strip goes to the bounded wall pass or the stock-left report. The app reports remaining reachable stock in elongated open pinch corridors after planning closed pockets. Closed pockets retain the land planner’s entry and ring policy.

At the same floor, a certified direct air gap of at most 5 mm stays down at feed. Other transfers use the motion-time chooser. Lifted lateral moves target 2 mm over the stock envelope along the swept route and use feed below the rapid floor. Their G1 feed respects the resolved and catalog machine feed limits and the catalog rapid speed when available. Cut and axial moves retain their existing feed settings.

## Motion in the app

For each part, the Chipwise paths use the same isolated top roughing job with a 12 mm flat end mill, 4.2 mm stepdown and 1.8 mm stepover. “Short runs” counts contiguous cutting motion under 36 mm. The chronological stock raster also counts short passes that removed material. A lift rises and then returns to a cutting or entry run. Sub-10 mm rapids are individual commanded blocks, including axial moves. Nominal time uses programmed feed and 10 m/min for rapids. Non-cut includes entries. Each experimental app capture used one programmed cut and lead feed of about 5,000 mm/min. [Canonical feed check](/tmp/s6-next-evidence/candidate8/constant-feed.txt)

Cadars figures come from the earlier study with its own pass grouping and depth scopes (Bracket below Z−1, Mold to Z−12.84 and Manifold to Z−34.5). Its Bracket run includes the counterbore and pocket. Mold and Manifold list the fed portion of non-cut time. The study gives Bracket rapids below 36 mm. Missing cells are unavailable in the reference. [Cadars comparison](../s6-reference/cadars_adaptive_comparison.md)

| Part | Path | Short runs <3D | Short removing passes <3D | Lifts | Rapids <10 mm | Cut (s) | Non-cut (s) | Total (s) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | Default Adaptive | 2525 | 1463 | 367 | 83 | 159.0 | 343.8 | 502.8 |
| Bracket | Land experimental | 52 | 43 | 80 | 12 | 159.0 | 99.5 | 258.5 |
| Bracket | Next experimental | 128 | 115 | 69 | 38 | 128.7 | 171.6 | 300.3 |
| Bracket | Cadars | 213 | — | 281 | — (190 under 36 mm) | 230 | 193 | 423 |
| Mold | Default Adaptive | 2686 | 1737 | 343 | 100 | 199.3 | 468.4 | 667.6 |
| Mold | Land experimental | 353 | 341 | 243 | 35 | 214.0 | 308.4 | 522.3 |
| Mold | Next experimental | 56 | 52 | 92 | 61 | 141.0 | 199.3 | 340.4 |
| Mold | Cadars | 68 | — | 153 | — | — | — (80 fed) | 388 |
| Manifold | Default Adaptive | 5820 | 4251 | 319 | 108 | 247.0 | 745.6 | 992.5 |
| Manifold | Land experimental | 146 | 146 | 37 | 16 | 595.2 | 282.3 | 877.5 |
| Manifold | Next experimental | 146 | 144 | 27 | 24 | 547.7 | 280.2 | 827.8 |
| Manifold | Cadars | 434 | — | 521 | — | — | — (233 fed) | 634 |

| Part | Next fed floor gaps ≤5 mm | Next lifts with fed XY | Next lateral rapids <10 mm | Next lift XY planes, min / max chart Z (mm) |
| --- | ---: | ---: | ---: | ---: |
| Bracket | 3 | 69 | 0 | -15.800 / 2.000 |
| Mold | 19 | 92 | 0 | -6.400 / 2.000 |
| Manifold | 364 | 27 | 0 | -2.200 / 2.000 |

A separate exact-stop estimate prices every canonical linear block on the generic XYZ profile. The exact-stop entry cell is unavailable when the default kernel uses analytic helices. Exact-stop non-cut excludes entries.

| Part | Path | Exact-stop cut (s) | Exact-stop non-cut (s) | Exact-stop entry (s) |
| --- | --- | ---: | ---: | ---: |
| Bracket | Default Adaptive | 717.3 | 692.3 | 1.2 |
| Bracket | Land experimental | 539.1 | 128.7 | 0.0 |
| Bracket | Next experimental | 445.1 | 213.0 | 0.0 |
| Mold | Default Adaptive | 916.6 | 562.1 | — |
| Mold | Land experimental | 977.9 | 313.2 | 142.1 |
| Mold | Next experimental | 453.1 | 167.5 | 142.1 |
| Manifold | Default Adaptive | 1,332.3 | 868.5 | — |
| Manifold | Land experimental | 2,763.5 | 203.8 | 227.5 |
| Manifold | Next experimental | 2,641.9 | 198.8 | 227.5 |

## Reachable residue

The common 0.094 mm floor raster sums area over the resolved levels. The kernel exclusion subtracts only cells first cleared by over-cap kernel strokes. The same ordered default Adaptive floor chords matched the frozen kernel input on all three parts at 0.00001 mm rounding. [Kernel chord comparison](/tmp/s6-next-evidence/kernel/pinned-floor-chord-match.txt)

Each land row uses its own reported slot contours. The next and kernel rows use the same next slot contours. Cadars reported a separate 0.5 mm heightmap volume of 177 mm³ on Bracket, 2,060 mm³ on Mold and 388 mm³ on Manifold. The reference gives neither the kernel exclusion nor a slot partition for those volumes.

| Part | Path | Raw residue (mm²) | After exclusion (mm²) | In slots after exclusion (mm²) | Outside slots after exclusion (mm²) | Reported slot polygons (mm²) |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Bracket | Default Adaptive | 46.195 | 46.195 | 0.000 | 46.195 | — |
| Bracket | Land experimental | 31.772 | 31.772 | 0.000 | 31.772 | 0.000 |
| Bracket | Next experimental | 696.674 | 696.674 | 0.000 | 696.674 | 0.000 |
| Mold | Default Adaptive | 350.271 | 350.271 | 327.366 | 22.904 | — |
| Mold | Land experimental | 1,071.703 | 583.796 | 436.931 | 146.865 | 760.805 |
| Mold | Next experimental | 4,568.616 | 4,080.709 | 689.098 | 3,391.611 | 1,018.442 |
| Manifold | Default Adaptive | 954.448 | 954.448 | 86.142 | 868.307 | — |
| Manifold | Land experimental | 1,212.003 | 841.175 | 502.242 | 338.933 | 877.196 |
| Manifold | Next experimental | 1,210.992 | 840.164 | 502.242 | 337.922 | 877.196 |

Bracket and Mold cut less of the reachable stock than the land plan, which contributes to their shorter nominal cuts. Bracket leaves stock alongside the right wall. Mold adds broad leftover stock at the L3 step and on the lower shoulders at L11 and L12. The reported slot polygons are accounted for in their own column. [Mold residue localisation](/tmp/s6-next-evidence/candidate8/mold/residue-delta-v5.txt)

The app publishes typed stock-left regions by floor. Counts and polygon areas are listed below. The app paths have no slot steps.

| Reported gap | Bracket count / mm² | Mold count / mm² | Manifold count / mm² |
| --- | ---: | ---: | ---: |
| `bounded_open_front_residue` | 7 / 719.759 | 6 / 4,386.905 | 10 / 27.651 |
| `bounded_pocket_front_stalled` | 0 / 0.000 | 5 / 1.314 | 11 / 439.410 |
| `centre_clearance_margin` | 7 / 83.375 | 23 / 386.487 | 25 / 180.496 |
| `engagement_limited_slot` | 0 / 0.000 | 7 / 1,018.442 | 4 / 877.196 |
| `no_certified_arrival` | 0 / 0.000 | 0 / 0.000 | 0 / 0.000 |
| `no_legal_helix_in_centre_domain` | 0 / 0.000 | 1 / 0.609 | 0 / 0.000 |
| `outside_tool_reach` | 4 / 1,146.634 | 17 / 361.809 | 68 / 343.125 |

The independent raster estimates engagement on floor cuts and has finite spatial and angular resolution.

| Part | Main level | Aim (°) | Main level p50 (°) | Main level p95 (°) | All-level peak (°) | All floor cut distance above 1.25× (%) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | L0 | 45.573 | 43.0 | 48.0 | 56.5 | 0.0000 |
| Mold | L11 | 45.573 | 43.0 | 48.5 | 56.5 | 0.0000 |
| Manifold | L2 | 45.573 | 4.5 | 43.0 | 57.5 | 0.0007 |

Bracket and Mold had no floor-cut samples above 1.25× the aim. Manifold recorded four over-cap raster strokes on L2, L3 and L6 totalling 0.298 mm. The peak reading was 57.5° against a 56.966° target cap. Each chord, depth and measured angle also appears in the land closed-pocket path. [Inherited Manifold stroke comparison](/tmp/s6-next-evidence/candidate8/manifold/override-inherited-proof.json)

## Verification

All app runs below completed the prepared-native audit. The Bracket replay used the digest-checked Run 49 camcheck pin. Mold and Manifold used the digest-checked production pin and the unchanged S6 flow acceptance wrapper. The pin represents fed axial withdrawals as fed links and reconstructs its own feeds. The motion table and real post use the feeds recorded by the app.

| Part | Pinned replay | Levels | Posted / exported cut chords | Wrong-direction distance (mm) | Engaged link distance (mm) | Raw entry diagnostics |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Bracket | [Pass](/tmp/s6-next-evidence/candidate8/bracket/accept/pin.log) | 7 | 9,933 / 9,933 | 0.000 | 0.000 | 0 |
| Mold | [Pass](/tmp/s6-next-evidence/candidate8/mold/accept/flow-acceptance.json) | 18 | 8,904 / 8,904 | 0.000 | 0.000 | 0 |
| Manifold | [Pass](/tmp/s6-next-evidence/candidate8/manifold/accept/flow-acceptance.json) | 12 | 63,139 / 63,139 | 0.000 | 0.000 | 0 |

The scratch LinuxCNC TCP test called the same lowering and strict post while bypassing only the experimental preview export gate. It checked that every posted lateral rapid cleared work Z10 and counted fed lateral blocks between Z0 and Z10. The post floor uses the operation’s Clearance Z setting with a setup minimum. G0 at a lower local Retract plane would require lowering to carry chronological swept-stock clearance evidence into the post’s existing rapid clearance certificate. Below-floor transfers here use feed.

| Part | Decoded blocks | Lateral rapids ≥Z10 | Fed lateral blocks between Z0 and Z10 | Max tip error (mm) | Receipt |
| --- | ---: | ---: | ---: | ---: | ---: |
| Bracket | 10506 | 0 | 35 | 0.000071 | [Readback](/tmp/s6-next-evidence/candidate8/bracket/strict-post/strict-post-result.json) |
| Mold | 18175 | 0 | 58 | 0.000085 | [Readback](/tmp/s6-next-evidence/candidate8/mold/strict-post/strict-post-result.json) |
| Manifold | 70866 | 0 | 26 | 0.000081 | [Readback](/tmp/s6-next-evidence/candidate8/manifold/strict-post/strict-post-result.json) |

The post retained its standard controller-managed M6 and measured gauge-length/travel warnings for these jobs.

The focused prepared-native workbench API check passed. [Test log](/tmp/s6-next-evidence/candidate8/api-final.log)

## Main-level pictures

- [Bracket L0](adaptive-flow-next-bracket-l0.png)
- [Mold L11](adaptive-flow-next-mold-l11.png)
- [Manifold L2](adaptive-flow-next-manifold-l2.png)

