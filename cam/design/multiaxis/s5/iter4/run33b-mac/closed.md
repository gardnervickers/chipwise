# Run 33b · Bites at pass commit

## Coverage

The half-area rule stopped the experiment after Phase 1. The pass-commit replay cleared 35.3%, 24.9%, 22.8% of the fixed targets. Each patch needed at least 50%. The planner source remains at the Run 32 default.

| Patch | Cleared / kernel area (mm²) | Coverage | Passes / stations | Bites | Bite length p50 / max (mm) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Manifold L2 bridge 1 | 4.939 / 14.001 | 35.3% | 23 / 360 | 18 | 1.125 / 1.500 |
| Manifold L2 bridge 2 | 2.795 / 11.206 | 24.9% | 63 / 504 | 15 | 0.750 / 0.750 |
| Mold L11 pinch | 18.993 / 83.259 | 22.8% | 18 / 1177 | 6 | 6.563 / 13.500 |

## Chronology and retraces

A scratch rebuild of the default planner reproduced all 15 archived after-paths through Manifold L2 and Mold L11, including pass, lead and link tags, finish records, and incoming transfers. The cut chronology on each target level uses the winning plan before motion processing. Every original committed cut chord has an exact geometric match in the frozen posted path. Motion processing contributes two additional cut chords on Manifold and seven on Mold. Independently sampling both original paths at R/64 cleared zero cells of the fixed scoring masks. [Replay parity](/private/tmp/s5-run33b/inputs/default/parity.json) · [Commit-to-post comparison](/private/tmp/s5-run33b/inputs/commit-comparison.json)

Each patch is a separate counterfactual. Prior levels use their frozen emitted sweeps. On the target level, each tagged cut run that borders the residual mask is replayed up to its commit end. The trial tests that end first, then earlier vertices in reverse order. Only exact, full-height same-pass chords connect the stations. Each accepted bite is stamped in both section and scheduled stock and reversed exactly. Unsuccessful station probes consume no path length. An exact forward return restores the original pass-end pose for the frozen continuation. Travel length below includes that offline return separately.

| Patch | Bites at pass end | Back along pass (mm) | Reverse bites (mm) | Return to pass end (mm) | Total exact fed travel (mm) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Manifold L2 bridge 1 | 0 | 6.771 | 18.213 | 6.771 | 31.754 |
| Manifold L2 bridge 2 | 1 | 2.054 | 10.875 | 2.054 | 14.983 |
| Mold L11 pinch | 0 | 25.561 | 41.250 | 25.561 | 92.372 |

## Engagement

The steering target is the section aim, **45.572996°** for all three patches. The normal ceiling is 50.130296° and the exact allowance cap is 56.966245°. The stepper tries R/8 and R/16 and headings inside a minimum turning radius of R/2. Among certified offers it ranks the measured peak by distance to the aim, then uses target removal and proximity as tie-breakers. A normal bite below four target cells can retry with the finishing allowance under the existing 1% length cap. The full-stroke measure includes all sampled stations. The patch measure weights only stations whose sampled disc first removes a fixed target cell, on each path’s own chronological stock.

| Patch | Bite full p50 / p95 / max | Kernel full p50 / p95 / max | Bite patch p50 / p95 / max | Kernel patch p50 / p95 / max | Added allowance (mm) | Level allowance |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Manifold L2 bridge 1 | 9.500° / 43.500° / 55.500° | 23.500° / 43.000° / 49.500° | 25.500° / 47.000° / 55.500° | 26.500° / 45.000° / 49.500° | 0.750 | 0.405% |
| Manifold L2 bridge 2 | 11.500° / 47.500° / 49.500° | 22.000° / 45.000° / 50.082° | 18.000° / 49.000° / 49.500° | 28.000° / 46.500° / 50.082° | 0.000 | 0.373% |
| Mold L11 pinch | 42.000° / 46.000° / 47.500° | 27.500° / 45.500° / 49.980° | 42.500° / 45.500° / 47.500° | 29.000° / 45.500° / 49.980° | 0.000 | 0.013% |

## Refusals, boundary slides and crossings

Each refused station appears once, under its limiting offer. Short valid prefixes under four target cells use the minimum column. A proposal that would leave the legal centre domain is clipped at the boundary and offered a forward tangent inside the declared band. The centre-domain allowance applies only to boundary contacts. The protected, load and climb checks still apply. The bands were 0.003340 mm on Manifold and 0.002402 mm on Mold. If the tangent offers and interior alternatives cannot make a cut, the station reports the certificate failure or no removal. A chord with no patch-cell hit can still continue when its true-radius disc samples find live section stock. Crossings are counted with the independent evaluator’s family metric. The trial used no route search and every accepted reverse passed the exact swept-chord proof.

| Patch | Load | Direction | Protected | No removal | Below minimum | Allowance budget | Exact retrace |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Manifold L2 bridge 1 | 128 | 8 | 5 | 197 | 4 | 0 | 0 |
| Manifold L2 bridge 2 | 224 | 61 | 1 | 202 | 1 | 0 | 0 |
| Mold L11 pinch | 10 | 0 | 12 | 1148 | 1 | 0 | 0 |

| Patch | Wall-hit offers | No legal tangent offer | Accepted slide chords (mm) | Same-family crossings before → after | Between-family before → after |
| --- | ---: | ---: | ---: | ---: | ---: |
| Manifold L2 bridge 1 | 8481 | 6789 | 1 (0.588) | 0 → 17 | 29 → 33 |
| Manifold L2 bridge 2 | 8671 | 6743 | 2 (1.500) | 0 → 3 | 29 → 29 |
| Mold L11 pinch | 30722 | 26473 | 7 (4.875) | 195 → 231 | 1 → 1 |

On bridge 2, load was the largest refusal bucket. In the Mold pinch, almost every station exhausted the removal-producing offers. Only one Mold bite followed the boundary, for 4.875 mm. The views show a strip removed from the near edge of each patch, with most of the kernel target still live.

## Later original cutting chords

Every later floor chord at the affected Z was compared twice, using the original stock and the bite-stamped stock as they stood immediately before that chord. A newly failing chord passed the relevant check in the original replay and failed it after the insertion. The combined column applies the ordinary section-or-scheduled fallback. Every subsequent floor chord at a lower Z was counted. Its section raster is rebuilt for that floor and the scheduled engagement probe is below the axial interval removed by the bites.

| Patch | Floor chords compared | Later lower-floor chords | New section fails count / mm | New scheduled fails count / mm | New combined fails count / mm |
| --- | ---: | ---: | ---: | ---: | ---: |
| Manifold L2 bridge 1 | 283 | 23001 | 0 / 0.000 | 0 / 0.000 | 0 / 0.000 |
| Manifold L2 bridge 2 | 23 | 23001 | 0 / 0.000 | 0 / 0.000 | 0 / 0.000 |
| Mold L11 pinch | 881 | 21325 | 0 / 0.000 | 0 / 0.000 | 0 / 0.000 |

### Independent planar replay

The offline path retains the original committed poses and inserts exact own-sweep retraces. The raw planar link counter applies travel inflation to those retraces, so its warnings are kept separate from proof of nominal removal-free travel. New cut direction and engagement are measured directly on the modified chronology.

| Patch | Wrong direction before → after (mm) | Over normal unrecorded before → after (mm) | Inflated link warnings before → after | R/64 target cells replayed / credited |
| --- | ---: | ---: | ---: | ---: |
| Manifold L2 bridge 1 | 0.000000 → 0.000000 | 0.158493 → 0.158493 | 0 → 57 | 562 / 562 |
| Manifold L2 bridge 2 | 0.000000 → 0.000000 | 0.158493 → 0.158493 | 0 → 31 | 318 / 318 |
| Mold L11 pinch | 0.000000 → 0.000000 | 0.000000 → 0.000000 | 0 → 218 | 2161 / 2161 |

## Machinist views

- [Manifold L2 bridge 1](manifold-l2-bridge-1.png)
- [Manifold L2 bridge 2](manifold-l2-bridge-2.png)
- [Mold L11 pinch](mold-l11-pinch.png)

The harness, masks, per-station results, and witness ledgers are under [/private/tmp/s5-run33b](/private/tmp/s5-run33b). The fixture-literal scan found no fixture names, dimensions, level indices or target coordinates in the scratch rule. The planner and production source diff against 9375e501 is empty.
