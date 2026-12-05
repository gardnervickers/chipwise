# S6 slice h

The closed-pocket candidate is `134055071af005212d3f0e2f489be79b486c2ca1` on `s6-pocket` from LAND `e18c5c33`.
The prepared-native app campaign failed the LAND gate.
Planning and replay were captured from 2026-12-04T22:12:25-05:00 through 2026-12-04T22:21:36-05:00.

## App results

The top roughing jobs used a 12 mm flat end mill, 4.2 mm stepdown, 1.8 mm stepover and a single programmed cutting feed of 5,000 mm/min. The chronological floor observer counts stock-removing passes shorter than 36 mm. Consecutive stretches on the same certified pass include only their cutting distance. In-floor links retain their feed travel classification. The 37 LAND observer inputs remained byte-identical with the joined-pass adapter. [LAND equivalence and joined-pass checks](/tmp/s6h/joined-observer-smoke/observer.log)

Residue uses the common floor raster and frozen LAND slot mask for all paths. Area is summed over levels.

| Part | Path | Short removing <3D | Slivers | Residue after exclusion (mm²) | In LAND slots (mm²) | Outside LAND slots (mm²) | Lifts | Rapids <10 mm | Exact-stop cut (s) | Nominal cut (s) | Nominal non-cut with entries (s) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | Default Adaptive | 1463 | 0 | 46.195 | 0.000 | 46.195 | 367 | 83 | 717.292 | 159.044 | 343.788 |
| Bracket | LAND | 43 | 3 | 31.772 | 0.000 | 31.772 | 80 | 12 | 539.085 | 159.039 | 99.503 |
| Bracket | Pocket | 43 | 3 | 31.772 | 0.000 | 31.772 | 80 | 12 | 539.085 | 159.039 | 99.503 |
| Mold | Default Adaptive | 1737 | 199 | 350.271 | 77.098 | 273.173 | 343 | 100 | 916.617 | 199.257 | 468.377 |
| Mold | LAND | 341 | 86 | 583.796 | 436.931 | 146.865 | 243 | 35 | 977.946 | 213.976 | 308.353 |
| Mold | Pocket | 335 | 86 | 583.796 | 436.931 | 146.865 | 243 | 35 | 1024.540 | 218.341 | 309.292 |
| Manifold | Default Adaptive | 4251 | 125 | 954.448 | 86.142 | 868.307 | 319 | 108 | 1332.307 | 246.970 | 745.554 |
| Manifold | LAND | 146 | 444 | 841.175 | 502.242 | 338.933 | 37 | 16 | 2763.452 | 595.207 | 282.263 |
| Manifold | Pocket | 167 | 183 | 805.667 | 502.242 | 303.425 | 58 | 16 | 1226.162 | 248.676 | 381.918 |

| Part | Short passes | Slivers | Residue | Manifold cut time | Constant feed | Prepared audit | Pinned replay | Strict post | LAND gate |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket | Pass | Pass | Pass | Pass | Pass | Pass | Pass | Pass | Pass |
| Mold | Pass | Pass | Pass | Pass | Pass | Pass | Pass | Pass | Pass |
| Manifold | Fail | Pass | Pass | Pass | Pass | Pass | Fail | Pass | Fail |

## Cadars reference

Cadars used different depth ranges and pass grouping and measured residue as volume on a 0.5 mm heightmap. Bracket rapid counts use a 36 mm cutoff. Mold and Manifold non-cut times cover fed motion. [Cadars comparison](../s6-reference/cadars_adaptive_comparison.md)

| Part | Runs <36 mm | Lifts | Short rapids | Cut (s) | Non-cut (s) | Residue (mm³) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | 213 | 281 | 190 | 230 | 193 | 177 |
| Mold | 68 | 153 | — | — | 80 fed | 2,060 |
| Manifold | 434 | 521 | — | — | 233 fed | 388 |

## Scope and wall coverage

The planner grows rings from the helix. When the next ring would reach the wall, it clips the offsets of the remaining stock to the legal center region. Engagement hysteresis keeps the loaded stretches. After each accepted stretch, it updates the cleared footprint and remaining stock by that cutter sweep. The last-band search reserves a quarter-radius wall band and splits eligible widths evenly. It tries bounded local continuations at turns and preserves the exact wall vertices when compaction would cross the existing inset.

The links use the adapter’s chronological stock and posted-space clearance tests. The audit continues to certify actual cutter motion and reports engagement-limited slots separately.

| Part | Open cutting chords matched | Open cuts and internal travel | Changed arrivals into open levels | Certified joins |
| --- | ---: | --- | --- | ---: |
| Bracket | 11,651 | Byte-identical | None | 0 |
| Mold | 21,787 | Byte-identical | L3, L6, L11 | 48 |
| Manifold | 5,180 | Byte-identical | L6, L8 | 1,450 |

Bracket’s complete operation motion matched LAND. In Mold and Manifold, the changed closed-pocket endpoints changed some transfers into the next open floors. The comparison preserves the ordered coordinates, move kinds and feeds and omits pass IDs, which can change after a pocket.
[Bracket comparison](/tmp/s6h/postable/bracket/open-arrivals.json) · [Mold comparison](/tmp/s6h/postable/mold/open-arrivals.json) · [Manifold comparison](/tmp/s6h/postable/manifold/open-arrivals.json)

| Part | Bounded pocket regions | Reported slot regions | Reported slot area (mm²) | Missed-arrival regions |
| --- | ---: | ---: | ---: | ---: |
| Bracket | 0 | 0 | 0.000 | 0 |
| Mold | 1 | 4 | 760.805 | 0 |
| Manifold | 11 | 4 | 877.196 | 0 |

Reported slot polygons measure geometric area. The gate uses the stock cells inside the frozen LAND slot polygons after the kernel exclusion.

| Part | Main level | Engagement p50 / p95 (°) | Peak (°) | Cut distance over 1.25× |
| --- | --- | ---: | ---: | ---: |
| Bracket | L0 | 42.0 / 46.5 | 57.0 | 0.00427% |
| Mold | L11 | 41.5 / 49.0 | 59.5 | 0.00732% |
| Manifold | L2 | 32.0 / 51.5 | 58.0 | 0.00300% |

The engagement observer uses the common floor raster and finite angular samples.
[Bracket witnesses](/tmp/s6h/postable/bracket/overcap.json) · [Mold witnesses](/tmp/s6h/postable/mold/overcap.json) · [Manifold witnesses](/tmp/s6h/postable/manifold/overcap.json)

## Verification

| Part | App plan time (s) | Posted/captured cut chords | Wrong direction (mm) | Engaged link (mm) | Entry diagnostics | Pinned | Strict LinuxCNC |
| --- | ---: | ---: | ---: | ---: | ---: | --- | --- |
| Bracket | 30.0 | 11651/11651 | 0.0 | 0.0 | 0 | [Pass](/tmp/s6h/postable/bracket/accept/pin.log) | [Pass](/tmp/s6h/postable/bracket/strict-post/strict-post-result.json) |
| Mold | 419.7 | 25943/25943 | 0.0 | 0.0 | 0 | [Pass](/tmp/s6h/postable/mold/accept/flow-acceptance.json) | [Pass](/tmp/s6h/postable/mold/strict-post/strict-post-result.json) |
| Manifold | 388.7 | 39616/39616 | 0.0 | 0.0 | 0 | [Fail](/tmp/s6h/postable/manifold/accept/flow-acceptance.json) | [Pass](/tmp/s6h/postable/manifold/strict-post/strict-post-result.json) |

Bracket used the digest-checked Run 49 pin. Mold and Manifold used the digest-checked production pin and unchanged S6 flow acceptance wrapper. The scratch LinuxCNC replay bypassed the experimental export gate and ran the strict post against the captured canonical path. [Indexed containment test](/tmp/s6h/focused-tests.log)

Manifold L0 had 43 short removing passes versus LAND’s 14. Across the other floors the count fell by eight. On L2, residue outside the frozen LAND slots fell from 66.480 to 62.833 mm².

The Manifold pin recorded one cutter contact with stock on a same-floor fed link at L6. It classified the event as rapid-through-stock and measured a contact volume of 3.78 × 10⁻⁸ mm³. The decoded link runs from chart XY (32.3750, 26.3267) to (27.0000, 30.0000) at Z −21.0000 mm. [Pinned safety evidence](/tmp/s6h/postable/manifold/accept/after-camcheck.json) · [Decoded move](/tmp/s6h/postable/manifold/accept/decoded.tsv:35581)

Manifold completed planning and audit in 388.7 s. The leading userspace CPU shares were stock tile sweeps (16.00%), stock archive hashing (14.71%), polygon boolean operations (12.54%) and stock archive material queries (11.87%). [Profile](/tmp/s6h/postable/manifold-hotspots.tsv)

Manifold has 2 above-cap raster samples on changed chords over 0.152 mm, with a peak of 57.5°. [Changed-chord comparison](/tmp/s6h/postable/manifold/engagement-change.json)

## Toolpaths by level

- [Manifold L2](adaptive-flow-pocket-manifold-l2.png)
- [Manifold L0](/tmp/s6h/postable/manifold/adaptive-flow-pocket-manifold-l0.png)
- [Bracket L0](/tmp/s6h/postable/bracket/adaptive-flow-pocket-bracket-l0.png)
- [Mold L11](/tmp/s6h/postable/mold/adaptive-flow-pocket-mold-l11.png)

## Patch replay

The scratch `git am` reproduced the commit tree on LAND and applied onto local `origin/main` at `c8e0a501`, where the LAND changes were already present. [LAND replay](/tmp/s6h/replay.hyILVW/on-land.log) · [Local main replay](/tmp/s6h/replay.hyILVW/on-main.log)
The candidate is held on `s6-pocket`.

`POCKET-FAIL Bracket=43 Mold=335 Manifold=167`

`DONE 134055071af005212d3f0e2f489be79b486c2ca1`
