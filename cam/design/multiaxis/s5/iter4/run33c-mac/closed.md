# Run 33c · Free-heading bites

The scratch replay cleared every cell of the three fixed target masks. Independent R/64 sampled-disc replay reproduced the full removal on all three. All patches passed the half-area bar. This completes the offline experiment. The planner and production sources have an empty diff against the Run 32 default.

## Coverage and feed cost

| Patch | Bite / kernel clear (mm²) | Bites / chained | Bite length p50 / max (mm) | Added cut mm / s | Added retrace + return mm / s | Bite total (s) | Kernel strokes | Kernel stroke mm / s | Kernel exact back-off mm / s | Kernel cut + back-off (s) | Kernel all fed (s) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Manifold L2 bridge 1 | 14.001 / 14.001 | 29 / 17 | 0.375 / 3.000 | 16.687 / 0.200 | 32.800 / 0.394 | 0.594 | 27 | 31.965 / 0.384 | 1.971 / 0.024 | 0.407 | 1.113 |
| Manifold L2 bridge 2 | 11.206 / 11.206 | 19 / 15 | 0.375 / 2.250 | 15.184 / 0.182 | 29.775 / 0.357 | 0.540 | 26 | 27.681 / 0.332 | 1.601 / 0.019 | 0.351 | 0.813 |
| Mold L11 pinch | 83.259 / 83.259 | 20 / 19 | 4.406 / 12.750 | 88.686 / 1.064 | 158.705 / 1.904 | 2.969 | 90 | 127.041 / 1.524 | 11.585 / 0.139 | 1.664 | 3.579 |

Times divide length by the archived operation feed of 4999.995 mm/min. The estimates omit acceleration and rapid time. For each contributing kernel stroke, exact back-off is the initial fed reverse along that same stroke. Kernel all-fed time adds other fed moves through to the next frozen kernel stroke, whether that stroke contributes to the patch or not. Our travel includes the exact forward or reverse sweeps that restore the frozen pass-end pose. [Kernel stroke and outgoing-move ledger](/private/tmp/s5-run33c/kernel_cost.json)

| Patch | Reverse own bites (mm) | Between stations (mm) | Return to pass end (mm) | Prior-edge travel proof (chords) | Kernel other fed (mm) | Kernel rapid (mm) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Manifold L2 bridge 1 | 16.687 | 12.181 | 3.931 | 122 | 58.850 | 20.581 |
| Manifold L2 bridge 2 | 15.184 | 12.074 | 2.517 | 124 | 38.433 | 19.072 |
| Mold L11 pinch | 88.686 | 41.384 | 28.636 | 731 | 159.628 | 41.134 |

Every inserted travel chord matched an already executed full-height floor cut edge in both endpoints. Each patch test starts from its original stock and is scored independently. A second single-threaded run reproduced all three paths, counters and certificate receipts. [Exact-travel proof](/private/tmp/s5-run33c/exact-travel-proof.json)

## Chronology and bite selection

The harness uses the frozen Run 33b winning plans before motion processing on the target floors and the default emitted sweeps on prior floors. The Run 33b trace reproduced all 15 prefix after-paths and tags. Each bordering pass is handled at its commit. The starting pose is its end. The eligible stations are its bordering vertices and every vertex created by its accepted bites. The nearest station is the one with shortest travel along those exact swept edges. Failed probes do not move the tool. Each accepted bite is stamped in both stock representations and reversed along its own edges. Stations can be revisited in another sweep after stock changes. An epoch stops on an exhausted target or a complete sweep without a qualifying bite. The successful epochs in this trial consumed their remaining targets during a sweep. [Baseline path parity](/private/tmp/s5-run33b/inputs/default/parity.json)

From a stop the first chord tries the whole circle at 5° spacing. It is chosen by target-cell removal from the certified offers at or below the aim, with section removal and aim proximity as tie-breakers. Subsequent chords try R/16 and R/32 and up to ±15° of steering within the R/4 minimum turn radius. An outward offer is redirected along the boundary tangent inside the declared band while the protected, climb, and load certificates still hold. Crossings are measured only. A normal bite that stops on load before the four-cell minimum can retry with recorded 1.25× allowance under the 1% level length cap.

## Engagement and allowance

The aim is **45.572996°**, with a normal ceiling of 50.130296° and a finishing ceiling of 56.966245°. The patch columns use length-weighted p50 / p95 / max at disc stations that first remove a fixed target cell in the corresponding chronological stock replay. Full-stroke figures include all stations of the contributing cuts.

| Patch | Bite patch p50 / p95 / max | Kernel patch p50 / p95 / max | Bite full p50 / p95 / max | Kernel full p50 / p95 / max | Largest first-chord peak | New allowance mm / level share |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Manifold L2 bridge 1 | 40.000° / 46.500° / 49.965° | 26.500° / 45.000° / 49.500° | 36.500° / 46.500° / 49.965° | 23.500° / 43.000° / 49.500° | 45.500° | 0.000 / 0.3717% |
| Manifold L2 bridge 2 | 40.000° / 46.500° / 49.000° | 28.000° / 46.500° / 50.082° | 39.000° / 46.500° / 49.000° | 22.000° / 45.000° / 50.082° | 45.500° | 0.000 / 0.3719% |
| Mold L11 pinch | 43.000° / 46.500° / 48.000° | 29.000° / 45.500° / 49.980° | 43.000° / 46.500° / 49.930° | 27.500° / 45.500° / 49.980° | 44.000° | 0.187 / 0.0165% |

## Refusals and crossings

Each failed station attempt is attributed to its limiting check. The separate first-heading aim column counts normal-limit chords that were offered above the stricter first-chord aim, including offers at stations that found another heading. Crossing counts are same-family evaluator counts for the target floor, with before and after measured on the same pre-motion path.

| Patch | Station attempts | Load | Direction | Protected | No removal | Below minimum | First offers over aim | Accepted slide chords | Same-family crossings before → after | Between-family before → after |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Manifold L2 bridge 1 | 311 | 48 | 65 | 0 | 161 | 8 | 319 | 0 | 0 → 17 | 29 → 29 |
| Manifold L2 bridge 2 | 432 | 130 | 67 | 0 | 211 | 5 | 567 | 4 | 0 → 14 | 29 → 29 |
| Mold L11 pinch | 624 | 177 | 141 | 1 | 277 | 8 | 559 | 33 | 195 → 212 | 1 → 1 |

No station was refused by either exact retrace or the allowance budget. The completed dry sweeps before full coverage numbered 18, 44, and 7 on bridge 1, bridge 2, and the pinch, respectively.

## Later original chords

Later original floor chords were checked against their own chronological baseline and against the bite-stamped stock. Lower-floor cuts were counted separately because their engagement probes are below the interval removed by these bites. Independent planar replay also preserved wrong-direction and unrecorded above-normal lengths exactly. Its raw inflated link counter reports the exact-sweep travel separately from the nominal radius proof.

| Patch | Same-floor chords compared | Later lower-floor chords | New section fails count / mm | New scheduled fails count / mm | New section-or-scheduled fails count / mm | Non-climb mm | Unrecorded over normal mm | Inflated link warnings |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Manifold L2 bridge 1 | 283 | 23001 | 0 / 0.000 | 0 / 0.000 | 0 / 0.000 | 0.000000 → 0.000000 | 0.158493 → 0.158493 | 0 → 81 |
| Manifold L2 bridge 2 | 89 | 23001 | 0 / 0.000 | 0 / 0.000 | 0 / 0.000 | 0.000000 → 0.000000 | 0.158493 → 0.158493 | 0 → 94 |
| Mold L11 pinch | 881 | 21325 | 0 / 0.000 | 0 / 0.000 | 0 / 0.000 | 0.000000 → 0.000000 | 0.000000 → 0.000000 | 0 → 429 |

## Machinist views

- [Manifold L2 bridge 1](manifold-l2-bridge-1.png)
- [Manifold L2 bridge 2](manifold-l2-bridge-2.png)
- [Mold L11 pinch](mold-l11-pinch.png)

Scratch source, fixed masks, replay paths and witness ledgers are under [/private/tmp/s5-run33c](/private/tmp/s5-run33c). The scratch rule’s literal scan found no fixture names, dimensions, depth or coordinates.
