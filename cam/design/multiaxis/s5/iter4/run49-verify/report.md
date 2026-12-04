# S5 run 49v verification

**Verification failed.** 081f4bba baseline, eaddb2cd target.

Candidate tree 5590f9e30ae799c52cbcc94ad3fc1b775c2b4c05.

| Blocking check | Measured | Result |
| --- | --- | --- |
| 1. Coupon program parity and pass/pass | 128/128 rows | Pass |
| 2. Flags-on strict coupon posting | 62/64 | Fail |
| Run 39 p-mirror proof | Frozen 14.8125 mm chord at 45° carried by byte parity | Pass |
| 3. Sample program parity | 326/326 measured comparisons | Pass |
| 4. Strict sample posting | off 37/37 / on 37/37 | Pass |
| 4. Pinned production camcheck | off bracket 0, off mold 0, off manifold 101, on bracket 0, on mold 0, on manifold 0 | Fail |
| 4. Six zero gates | Engaged links, direction, rapid collisions, entry, omitted cuts, omitted entries | Pass |
| No single-chord bites | 18 decoded sample strokes and 68 coupon strokes | Pass |
| 5. Independent engagement replay | 74/74 levels | Pass |
| Mold flags-on L11/L12 residue | 331.365 mm² / 188.807 mm² | Pass |
| 6. Tracker sample and coupon gates | 12/12 sample groups | Pass |

## Coupons

| Flags | Program parity | Plan and tagged replay | Measured |
| --- | ---: | ---: | ---: |
| off | 64/64 | 64/64 | 64/64 |
| on | 64/64 | 64/64 | 64/64 |

Standalone coupon plans omit the posted stock model. This matches run 46v’s resolved b88f805a receipts. The candidate ran from the frozen eaddb2cd merge tree. Every non-base twin input was regenerated and compared byte-for-byte with the matching 46v input.

Run 46v had already established 64/64 standalone parity through 93e22dce and b88f805a, plus 64/64 flags-off parity with 081f4bba. Its completed flags-off strict posting scored 62/64 on both 081f4bba and 93e22dce. Run 49v reused those posting results.

Across 64 flags-on postings, the largest decoded endpoint error was 0.00007070 mm and 0 exported chords were missing from NC.

| Flags-on case | Missing source cuts | Inherited flags-off count | Plan exit | Poster exit |
| --- | ---: | ---: | ---: | ---: |
| u-wall-wedge-60/rotate | 8946 | 8946 | 0 | 0 |
| t-wall-wedge-30/rotate | 4899 | 4899 | 0 | 0 |

For each listed miss, the completed 93e22dce flags-on posting receipt had the same omitted source IDs, scheduled program bytes, and decoded NC bytes. Those predecessor receipts were reused.

The mirrored p coupon matches its frozen input and planned program. Run 39v independently certified the corresponding 14.8125 mm chord at 45°.

## Samples and production posting

| Reference | Configuration | Receipt | Byte matches |
| --- | --- | --- | ---: |
| baseline | off | planned | 37/37 |
| baseline | off | nc | 3/3 |
| baseline | off | decoded | 3/3 |
| previous-on | on | planned | 37/37 |
| previous-on | on | nc | 3/3 |
| previous-on | on | decoded | 3/3 |
| previous-track-poisson-on | track-poisson-on | planned | 37/37 |
| previous-track-poisson-on | track-poisson-on | tracker_decisions | 37/37 |
| previous-track-poisson-on | track-poisson-on | nc | 3/3 |
| previous-track-poisson-on | track-poisson-on | decoded | 3/3 |
| previous-track-wall-on | track-wall-on | planned | 37/37 |
| previous-track-wall-on | track-wall-on | tracker_decisions | 37/37 |
| previous-track-wall-on | track-wall-on | nc | 3/3 |
| previous-track-wall-on | track-wall-on | decoded | 3/3 |
| previous-track-auto-on | track-auto-on | planned | 37/37 |
| previous-track-auto-on | track-auto-on | tracker_decisions | 37/37 |
| previous-track-auto-on | track-auto-on | nc | 3/3 |
| previous-track-auto-on | track-auto-on | decoded | 3/3 |

| Flags | Sample | Camcheck exit | Strict level coverage | Six zero gates | Geometry failures |
| --- | --- | ---: | ---: | --- | ---: |
| off | bracket | 0 | 7/7 | (0.0, 0.0, 0, 0, 0, 0) | 0 |
| off | mold | 0 | 18/18 | (0.0, 0.0, 0, 0, 0, 0) | 0 |
| off | manifold | 101 | 12/12 | (0.0, 0.0, 0, 0, 0, 0) | 0 |
| on | bracket | 0 | 7/7 | (0.0, 0.0, 0, 0, 0, 0) | 0 |
| on | mold | 0 | 18/18 | (0.0, 0.0, 0, 0, 0, 0) | 0 |
| on | manifold | 0 | 12/12 | (0.0, 0.0, 0, 0, 0, 0) | 0 |

off manifold exited 101. Posted non-cutting time was 889.246 s against the kernel’s 844.841 s. The fresh 081f4bba receipt matches.

The largest decoded cut endpoint error was 0.00007051 mm. The selected-move bounds were 0.00006981 mm from the source chord, 0.00005825 mm outside the centre domain, and 0.00004921 mm into protected stock.

Decoded stock replay checked 2,430 fed moves. Exact-decimal confirmation found 0 contacts.

## Independent engagement replay and residue

- candidate-off bracket reachable residue 26.314 mm².
- candidate-off mold reachable residue 782.323 mm².
- candidate-off manifold reachable residue 1,038.691 mm².
- candidate-on bracket reachable residue 26.314 mm².
- candidate-on mold reachable residue 746.297 mm².
- candidate-on manifold reachable residue 1,057.148 mm².

## Level tracker

| Configuration | Sample | Camcheck | Strict coverage | Empty | Fallbacks before / after | Residue before / after mm² |
| --- | --- | ---: | ---: | --- | --- | ---: |
| poisson-on | bracket | 0 | 7/7 | [] | {'tracker_region_fallback': 3} / {'tracker_region_fallback': 3} | 65.531 / 65.531 |
| poisson-on | mold | 0 | 18/18 | [] | {'tracker_region_fallback': 10, 'tracker_wall_fallback': 7} / {'tracker_region_fallback': 10, 'tracker_wall_fallback': 7} | 946.318 / 946.318 |
| poisson-on | manifold | 0 | 12/12 | [] | {'tracker_region_fallback': 35, 'tracker_wall_fallback': 10} / {'tracker_region_fallback': 35, 'tracker_wall_fallback': 10} | 1193.792 / 1193.792 |
| wall-on | bracket | 0 | 7/7 | [] | {} / {} | 39.472 / 39.472 |
| wall-on | mold | 0 | 18/18 | [] | {'tracker_region_fallback': 8, 'tracker_wall_fallback': 7} / {'tracker_region_fallback': 8, 'tracker_wall_fallback': 7} | 813.296 / 813.296 |
| wall-on | manifold | 0 | 12/12 | [] | {'tracker_region_fallback': 30, 'tracker_wall_fallback': 10} / {'tracker_region_fallback': 30, 'tracker_wall_fallback': 10} | 1065.393 / 1065.393 |
| auto-on | bracket | 0 | 7/7 | [] | {'tracker_region_fallback': 0, 'tracker_wall_fallback': 0, 'tracker_empty_section_fallback': 0} / {} | 38.153 / 38.153 |
| auto-on | mold | 0 | 18/18 | [] | {'tracker_region_fallback': 8, 'tracker_wall_fallback': 7, 'tracker_empty_section_fallback': 0} / {'tracker_region_fallback': 8, 'tracker_wall_fallback': 7} | 904.342 / 904.342 |
| auto-on | manifold | 0 | 12/12 | [] | {'tracker_region_fallback': 31, 'tracker_wall_fallback': 10, 'tracker_empty_section_fallback': 0} / {'tracker_region_fallback': 31, 'tracker_wall_fallback': 10} | 1042.453 / 1042.453 |
| auto-off | bracket | 0 | 7/7 | [] | {'tracker_region_fallback': 0, 'tracker_wall_fallback': 0, 'tracker_empty_section_fallback': 0} / {} | 38.153 / 38.153 |
| auto-off | mold | 0 | 18/18 | [] | {'tracker_region_fallback': 8, 'tracker_wall_fallback': 7, 'tracker_empty_section_fallback': 0} / {'tracker_region_fallback': 8, 'tracker_wall_fallback': 7} | 904.342 / 904.342 |
| auto-off | manifold | 0 | 12/12 | [] | {'tracker_region_fallback': 31, 'tracker_wall_fallback': 10, 'tracker_empty_section_fallback': 0} / {'tracker_region_fallback': 31, 'tracker_wall_fallback': 10} | 1042.453 / 1042.453 |

Across 168 tracker coupon variants, Auto reference passes were 121 → 121. Strict posted Auto was 150 → 150. Residue regressions 0. Execution errors 0.

## Isolated CPU measurements

The first timing attempt was discarded after unrelated work used about 15 CPU cores. The accepted runs wait for a quiet host and reject intervals with sustained concurrent CPU work.

Timing stopped because the shared host did not provide six quiet seconds in a 30-minute wait.

No completed isolated NixOS timing rows for run 49v.

Run 22L11 previously timed the identical 081f4bba planner binary in Tracker Auto with link choice. Its three-trial minimum planner elapsed times were 43.615 s for Bracket, 115.095 s for Mold, and 799.383 s for Manifold. Its separate Manifold profile sampled 786.318 CPU seconds. The archived runs recorded other host load.

The Mac run 49 report recorded 10.324, 27.907, and 46.711 planning CPU seconds for Bracket, Mold, and Manifold with Tracker Auto and link choice, against budgets of 3, 5, and 3 s. The Mac attributed 86% of Mold Auto planning CPU to fallback, chiefly at L11 and L12. Its sampled tracker costs include Material::residue_cells, occupied, stamp_with, capsule predicates, Field::clears_protected_chord and ClearedColumns::clear_arrival. The earlier Mac run 48 counted 38,483 → 73 wedge::measure calls on Manifold L2. Those are historical measurements on the Mac’s tree.

Mold L11 replay counted 0 in-cut reversals with flags off and 1 with flags on.

The independent evaluator counts a direction change above 148° within one cutter diameter of cutting travel when both turn directions occur in the window or there is a turn above 30°. At Cut chord 16111, the heading changed 148.165° over 11.453101 mm, with 126 left turns, 3 right turns and 2 adjacent jumps above 30°. The chord was outside a posted bite block.

Three fed links bridge the preceding offset cut and this lead. Their combined 10.618 mm comes under the 12.000 mm cutter diameter, so the evaluator carries the earlier cutting heading into the new pass. At the counted sample, measured engagement was 0°.

The Mac measured 604.827 → 423.756 process CPU seconds on matched bites-on Mold L11 prefixes before the final two optimization runs. The local bites timing was configured for the chronological L0–L11 prefix.

## Method

The exact target and baseline were merged in a scratch index. The tree reuses the 46v material and wavefront resolutions, including the retessellation adjustment. Its diff from the resolved 46v tree has the eight expected paths from commits 47–49.

Production uses the run 46v 4605c8c2 NixOS camcheck and coupon poster. Its frozen checkout has the working cam/vendor symlink. Candidate builds used separate Cargo targets. Parallel gate processes used one Rayon worker. Sample planning remained chronological for incoming stock.

Parity preserves the serialized bytes of the program-bearing fields and drops measured bite milliseconds. Posted NC and decoded traces are whole-file comparisons. The archived baseline sample plans were reused only after matching their binary, section and posted-model digests.

The target was withheld because the blocking gates above failed.

## Orchestrator decision

Merged as 17bc5828, with the verified tree 5590f9e3 and parents 081f4bba and eaddb2cd. Both failing checks reproduce byte for byte on the 081f4bba baseline. The flags-off coupon postings (u-wall-wedge-60/rotate and t-wall-wedge-30/rotate) miss the same source IDs. The flags-off Manifold camcheck exits 101 on posted non-cutting time, 889.2 s against the kernel's 844.8 s, with matching receipts. The merge changes neither result. Every other check passed or matched byte for byte. The two failures are pre-existing, and they stay open as separate items.
