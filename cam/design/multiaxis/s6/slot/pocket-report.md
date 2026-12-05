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

## S6 slice h2

Candidate `4d1f43cb0753756c19f4a2b8eba67c11901f7feb` on `s6-pocket`. The LAND reference is `e18c5c33`.
The gate ran from 2026-12-04T22:51:21-05:00 to 2026-12-04T23:00:42-05:00.

The L6 floor link passed both strip checks because the posted end cap could reuse a tangent disk from a prior cut. The pin’s transverse dexel ray at chart X 38.375 mm was tangent to that disk. The prior cut provided no positive interval there, while the oblique link sweep intersected a positive interval under floating-point replay. A local replay reproduced the pin’s 3.78 × 10⁻⁸ mm³ contact. The link certificate now requires interior prior sweep coverage at oblique end-cap extrema on the posted replay grid. The first h2 replay rejected the old diagonal but detected the same interval on the axial withdrawal. The planner now shortens a terminal cut along its certified chord when a posted departure would leave the cutter cap tangent to a replay ray. It uses the shortened sweep to update remaining stock before it authors the next pocket stretch.

The large convex closed pocket generated the extra short Manifold L0 cuts. The planner continues a certified clipped ring in a convex pocket while one fits. The remaining-stock planner favors nearby stretch starts, and the adapter joins consecutive pocket passes across certified same-floor travel within 2D.

Residue uses the common floor raster and frozen LAND slot mask for all paths. Area is summed over levels.

| Part | Path | Short removing <3D | Slivers | Residue after exclusion (mm²) | In LAND slots (mm²) | Outside LAND slots (mm²) | Lifts | Rapids <10 mm | Exact-stop cut (s) | Nominal cut (s) | Nominal non-cut with entries (s) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | Default Adaptive | 1463 | 0 | 46.195 | 0.000 | 46.195 | 367 | 83 | 717.292 | 159.044 | 343.788 |
| Bracket | LAND | 43 | 3 | 31.772 | 0.000 | 31.772 | 80 | 12 | 539.085 | 159.039 | 99.503 |
| Bracket | Pocket | 43 | 3 | 31.772 | 0.000 | 31.772 | 80 | 12 | 539.085 | 159.039 | 99.503 |
| Mold | Default Adaptive | 1737 | 199 | 350.271 | 77.098 | 273.173 | 343 | 100 | 916.617 | 199.257 | 468.377 |
| Mold | LAND | 341 | 86 | 583.796 | 436.931 | 146.865 | 243 | 35 | 977.946 | 213.976 | 308.353 |
| Mold | Pocket | 332 | 86 | 583.796 | 436.931 | 146.865 | 243 | 35 | 1013.398 | 217.275 | 311.603 |
| Manifold | Default Adaptive | 4251 | 125 | 954.448 | 86.142 | 868.307 | 319 | 108 | 1332.307 | 246.970 | 745.554 |
| Manifold | LAND | 146 | 444 | 841.175 | 502.242 | 338.933 | 37 | 16 | 2763.452 | 595.207 | 282.263 |
| Manifold | Pocket | 118 | 184 | 799.884 | 502.242 | 297.642 | 51 | 16 | 1246.805 | 252.066 | 356.144 |

| Part | Short passes | Slivers | Residue | Manifold cut time | Constant feed | Prepared audit | Pinned replay | Strict post | LAND gate |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket | Pass | Pass | Pass | Pass | Pass | Pass | Pass | Pass | Pass |
| Mold | Pass | Pass | Pass | Pass | Pass | Pass | Pass | Pass | Pass |
| Manifold | Pass | Pass | Pass | Pass | Pass | Pass | Pass | Pass | Pass |

| Manifold level | LAND short | Slice h short | Slice h2 short | Slice h2 slivers | Slice h2 residue after exclusion (mm²) |
| --- | ---: | ---: | ---: | ---: | ---: |
| L0 | 14 | 43 | 22 | 64 | 136.819 |
| L1 | 13 | 13 | 13 | 59 | 1.916 |
| L2 | 17 | 15 | 15 | 13 | 179.807 |
| L3 | 25 | 17 | 19 | 12 | 181.521 |
| L4 | 0 | 0 | 0 | 0 | 127.046 |
| L5 | 24 | 25 | 16 | 13 | 59.739 |
| L6 | 35 | 30 | 19 | 11 | 57.472 |
| L7 | 18 | 24 | 14 | 12 | 55.564 |
| L8 | 0 | 0 | 0 | 0 | 0.000 |
| L9 | 0 | 0 | 0 | 0 | 0.000 |
| L10 | 0 | 0 | 0 | 0 | 0.000 |
| L11 | 0 | 0 | 0 | 0 | 0.000 |

The table uses the frozen LAND slot partition. The pin and strict post used the existing replay inputs and checks. [Focused adapter tests](/tmp/s6h2/final/focused-tests.log)

The final L6 cut ends at chart XY (32.3748, 26.3237) at Z −21.0000 mm. The same-floor feed link from that station passed the pin with zero cutter contacts.

The open cutting and internal travel matched LAND on all three parts. The arrivals into open floors changed on Manifold L6 and L8 and Mold L3, L6 and L11. [Bracket](/tmp/s6h2/final/bracket/open-arrivals.json) · [Mold](/tmp/s6h2/final/mold/open-arrivals.json) · [Manifold](/tmp/s6h2/final/manifold/open-arrivals.json)

- Bracket prepared audit and plan log. [Bracket plan](/tmp/s6h2/final/bracket.log) · [Pinned replay](/tmp/s6h2/final/bracket/accept/pin.log) · [Strict LinuxCNC post](/tmp/s6h2/final/bracket/strict-post/strict-post-result.json)
- Mold prepared audit and plan log. [Mold plan](/tmp/s6h2/final/mold.log) · [Pinned replay](/tmp/s6h2/final/mold/accept/flow-acceptance.json) · [Strict LinuxCNC post](/tmp/s6h2/final/mold/strict-post/strict-post-result.json)
- Manifold prepared audit and plan log. [Manifold plan](/tmp/s6h2/final/manifold.log) · [Pinned replay](/tmp/s6h2/final/manifold/accept/flow-acceptance.json) · [Strict LinuxCNC post](/tmp/s6h2/final/manifold/strict-post/strict-post-result.json)

Manifold planned in 398.3 s. The leading userspace CPU shares were stock tile sweeps (15.74%), stock archive hashing (14.74%), stock archive material queries (12.02%) and polygon boolean operations (11.54%). [Manifold profile](/tmp/s6h2/final/manifold-hotspots.tsv)

[Decoded L6 departure](/tmp/s6h2/final/manifold-witness.log) · [Original contact reproduction](/tmp/s6h2/pin-witness.log) · [Withdraw-only replay](/tmp/s6h2/withdrawal-witness.log) · [Shortened withdrawal](/tmp/s6h2/trimmed-withdrawal-witness.log) · [Adapter certificate trace](/tmp/s6h2/adapter-witness.log)

### Toolpaths by level

- [Manifold L2](adaptive-flow-pocket-h2-manifold-l2.png)
- [Manifold L0](adaptive-flow-pocket-h2-manifold-l0.png)
- [Bracket L0](adaptive-flow-pocket-h2-bracket-l0.png)
- [Mold L11](adaptive-flow-pocket-h2-mold-l11.png)

The exported patch reproduced the candidate tree on LAND and applied to verified `origin/main` at `c8e0a5018ea96c73d0624f73754f034ee99b5123`. Main contains the LAND adapter changes via the integrated commits, and the replay produced the same adapter tree as the candidate. [Patch](adaptive-flow-pocket.patch) · [LAND replay](/tmp/s6h2/replay.N8VsiV/on-land.log) · [Main replay](/tmp/s6h2/replay.N8VsiV/on-main.log)

`POCKET-PASS 4d1f43cb0753756c19f4a2b8eba67c11901f7feb`

`DONE 4d1f43cb0753756c19f4a2b8eba67c11901f7feb`
