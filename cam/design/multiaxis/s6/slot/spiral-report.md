# S6 slice g

The spiral at `5005b34e982220fe674beb6ac8b91ae4199e4353` failed the LAND gate. It beat the short-pass limits on all three parts. All three left more reachable stock than LAND, Bracket and Mold left more slivers, and Manifold exceeded the exact-stop cutting-time limit. The patch is held. The candidate and the final checks below use `s6-spiral` based on LAND `e18c5c33`.

The app grows pocket rings from the helix until the next full outward ring would reach the wall. Open stock starts from the blank edge. The planner calculates each subsequent offset from the actual stock left by the preceding cutter sweep. It tries rounded whole offsets where corner load blocks the nominal advance. Within an island, the next accepted pass starts at the preceding pass end and its tangential step is at most 5 mm. A stalled island leaves a typed stock region. The native adapter certifies travel between islands and uses feed for lateral transfers below the rapid floor.

## App results

The isolated top roughing jobs use a 12 mm end mill, 4.2 mm stepdown and 1.8 mm stepover. A short removing pass is under 36 mm and removes stock on the chronological 0.094 mm floor raster. The residue total sums reachable floor area across levels after the kernel exclusion. Every path uses LAND’s frozen slot polygons for the inside and outside partition. Exact-stop times price each emitted linear block on the generic XYZ profile.

| Part | Path | Short removing <3D | Slivers | Residue after exclusion (mm²) | In LAND slots (mm²) | Outside LAND slots (mm²) | Lifts | Rapids <10 mm | Exact-stop cut (s) | Nominal cut (s) | Nominal non-cut with entries (s) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | Default Adaptive | 1463 | 0 | 46.195 | 0.000 | 46.195 | 367 | 83 | 717.292 | 159.044 | 343.788 |
| Bracket | LAND | 43 | 3 | 31.772 | 0.000 | 31.772 | 80 | 12 | 539.085 | 159.039 | 99.503 |
| Bracket | Spiral | 0 | 9 | 44.886 | 0.000 | 44.886 | 6 | 8 | 2169.104 | 915.139 | 5.058 |
| Mold | Default Adaptive | 1737 | 199 | 350.271 | 77.098 | 273.173 | 343 | 100 | 916.617 | 199.257 | 468.377 |
| Mold | LAND | 341 | 86 | 583.796 | 436.931 | 146.865 | 243 | 35 | 977.946 | 213.976 | 308.353 |
| Mold | Spiral | 30 | 228 | 7375.729 | 436.931 | 6938.798 | 20 | 28 | 1683.477 | 604.912 | 79.665 |
| Manifold | Default Adaptive | 4251 | 125 | 954.448 | 86.142 | 868.307 | 319 | 108 | 1332.307 | 246.970 | 745.554 |
| Manifold | LAND | 146 | 444 | 841.175 | 502.242 | 338.933 | 37 | 16 | 2763.452 | 595.207 | 282.263 |
| Manifold | Spiral | 104 | 216 | 1401.776 | 502.242 | 899.534 | 25 | 15 | 3675.678 | 860.855 | 176.022 |

| Part | Short passes | Slivers | Reachable residue | Manifold exact-stop cut | Prepared audit | Pinned replay | Strict post |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket | Pass | Fail | Fail | — | Pass | Pass | Pass |
| Mold | Pass | Fail | Fail | — | Pass | Pass | Pass |
| Manifold | Pass | Pass | Fail | Fail | Pass | Pass | Pass |

Mold L3 and L12 account for 6,353.499 mm² of residue outside the reserved slots. Manifold L2 alone leaves 216.264 mm² outside the slots, against 66.480 mm² on LAND. Requiring a continuous certified offset leaves stock when the contour cannot advance around a corner. Manifold also repeats long laps over cleared stock while another portion of the contour is still removing material. Planning the final Manifold operation took 2,036 s on this run.

An earlier app prototype allowed a new arrival when a short continuation failed. Its removing counts were 0, 17 and 56 in Bracket, Mold and Manifold order. Reachable residue was 60.135, 899.086 and 1,977.882 mm². It passed the prepared-native, pinned and strict post checks and took 1,986.626 s of exact-stop Manifold cutting time. [Earlier app results](/tmp/s6g/app-fourth/results.md)

The prior Cadars study used different job depths and pass grouping. Its timed Mold and Manifold non-cut figures cover fed motion. It measured residual volume on a 0.5 mm heightmap. [Cadars reference](../s6-reference/cadars_adaptive_comparison.md)

| Part | Cadars runs under 36 mm | Lifts | Short rapids | Cut (s) | Non-cut (s) | Residual volume (mm³) |
| --- | --- | --- | --- | --- | --- | --- |
| Bracket | 213 | 281 | 190 under 36 mm | 230 | 193 | 177 |
| Mold | 68 | 153 | — | — | 80 fed | 2060 |
| Manifold | 434 | 521 | — | — | 233 fed | 388 |

## Continuity and engagement

| Part | Main level | Adjacent cut passes with continuous motion, all levels | Cut feed (mm/min) | Aim (°) | Main level p50 / p95 (°) | Peak (°) | Cut distance sampled above 1.25× |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket | L0 | 183 | 5,000.0 | 45.57 | 4.5 / 32.5 | 56.0 | 0.0000% |
| Mold | L11 | 143 | 5,000.0 | 45.57 | 5.0 / 27.5 | 56.5 | 0.0000% |
| Manifold | L2 | 875 | 5,000.0 | 45.57 | 4.5 / 43.0 | 57.0 | 0.0001% |

The independent raster observer found one above-cap stroke on Manifold L7. It sampled 57.0° against the 56.966° cap across 0.074 mm. Bracket and Mold had zero above-cap samples. [Manifold stroke coordinates](/tmp/s6g/offset-app/manifold/overcap.json)

## Stock left in the app

| Part | Bounded open regions | Bounded pocket regions | Reported slot regions | Reported slot polygon area (mm²) | Skipped arrival regions |
| --- | --- | --- | --- | --- | --- |
| Bracket | 7 | 0 | 0 | 0.000 | 0 |
| Mold | 6 | 11 | 4 | 760.805 | 0 |
| Manifold | 10 | 11 | 4 | 877.196 | 0 |

The reported slot polygon area and the raster’s measured residue inside the LAND slot mask use different geometries.

## Verification

Prepared-native planning ran from 2026-12-04T20:59:34-05:00 through 2026-12-04T21:38:11-05:00. Bracket used the digest-checked Run 49 pin. Mold and Manifold used the digest-checked production pin and unchanged S6 flow acceptance wrapper. The scratch post lowered and decoded the captured canonical path with the experimental export gate bypassed.

| Part | Posted / captured cut chords | Wrong-direction distance (mm) | Engaged link distance (mm) | Entry diagnostics | Decoded blocks | Lateral rapids at or above Z10 | Fed lateral blocks between Z0 and Z10 | Pinned replay | Strict post |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket | 31,353 / 31,353 | 0.000 | 0.000 | 0 | 31380 | 3 | 3 | [Pass](/tmp/s6g/offset-app/bracket/accept/pin.log) | [Pass](/tmp/s6g/offset-app/bracket/strict-post/strict-post-result.json) |
| Mold | 26,978 / 26,978 | 0.000 | 0.000 | 0 | 35812 | 13 | 7 | [Pass](/tmp/s6g/offset-app/mold/accept/flow-acceptance.json) | [Pass](/tmp/s6g/offset-app/mold/strict-post/strict-post-result.json) |
| Manifold | 73,272 / 73,272 | 0.000 | 0.000 | 0 | 79993 | 21 | 4 | [Pass](/tmp/s6g/offset-app/manifold/accept/flow-acceptance.json) | [Pass](/tmp/s6g/offset-app/manifold/strict-post/strict-post-result.json) |


## Toolpaths by level

- [Bracket L0](adaptive-flow-spiral-bracket-l0.png) · [App capture](/tmp/s6g/offset-app/bracket-plan.json) · [Stock raster](/tmp/s6g/offset-app/bracket/stock.json) · [Engagement witnesses](/tmp/s6g/offset-app/bracket/overcap.json)
- [Mold L11](adaptive-flow-spiral-mold-l11.png) · [App capture](/tmp/s6g/offset-app/mold-plan.json) · [Stock raster](/tmp/s6g/offset-app/mold/stock.json) · [Engagement witnesses](/tmp/s6g/offset-app/mold/overcap.json)
- [Manifold L2](adaptive-flow-spiral-manifold-l2.png) · [App capture](/tmp/s6g/offset-app/manifold-plan.json) · [Stock raster](/tmp/s6g/offset-app/manifold/stock.json) · [Engagement witnesses](/tmp/s6g/offset-app/manifold/overcap.json)
