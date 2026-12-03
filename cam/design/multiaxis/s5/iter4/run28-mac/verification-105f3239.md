# S5 run 28b independent verification

The release build used detached commit `105f3239b8e65948faab13a12130aba7f22526f9` and the requested offline Nix command. I ran the checked-in splitter directly and rebuilt both diagnostic harnesses from source in the output directory. The input decks, B+A reference artifacts, production camcheck, and original scratch tree were used read-only.

| Claim | Claimed | Reproduced | Verdict |
| --- | --- | --- | --- |
| 1. Direct whole-schedule replay at `105f3239` | Manifold 12/12 and Mold 18/18 path arrays byte-identical to B+A. Six posted zeros per sample. Non-cutting 986.873 / 844.841 s with exit 101 for Manifold and 260.159 / 542.651 s with exit 0 for Mold. | Manifold 9/12 (L0, L1, L3 differ), 984.321 / 844.841 s, exit 101. Mold 18/18, 260.159 / 542.651 s, exit 0. Both had six posted zeros. The separately certified B+A finisher schedules match every claimed value. | MISMATCH |
| 2. Seeded kernel finisher | 28 / 14 / 193 floor chords, zero appended, reductions 6.099 / 1.264 / 51.545 mm², and the stated refusal counts and residues. | Every requested count and area reproduced. See the finisher tables below. | MATCH |
| 3. Split stop trace | Zero starts reaching body in all ten windows, the listed refusals, and 11 loads at 51.0° outside the masks. | All ten windows reproduced. All 11 refused chords missed the masks. See the trace table below. | MATCH |
| 4. Literal source diff | No fixture literals, coordinates, or level predicates. | No listed fixture numbers or fixture labels. Five added lines contain synthetic unit-test points. A sixth grep hit is the `ARCS` table of dimensionless parameter pairs. No numeric level or depth gates. | MISMATCH on the literal coordinate claim. The fixture-specific check matches. |

## Whole schedules

The four runs used the same cached production camcheck with SHA-256 `c99bad6e1c81651cb0cb7380291df26b5cbfc17d5bc22b53d4a624125ff6acc3`. I compared the exact serialized `after_path` bytes and checked incoming transfers separately. The supplied hash manifest covers Mold L0–L17. I validated those hashes against the saved `09d1fdeb` artifacts and rehashed the saved `09d1fdeb` Manifold artifacts. All 12 Manifold arrays also matched the earlier run 27 B+A capture.

The *Kernel finisher feasibility* receipt describes a finisher applied to B+A. I replayed that schedule as well as the checked-in splitter to test the two interpretations of claim 1.

| Schedule | Sample | Path arrays matching B+A | Incoming transfers differing | Posted zero checks | Non-cutting candidate / kernel (s) | Exit |
| --- | --- | --- | --- | --- | --- | --- |
| Direct `105f3239` | Manifold | 9/12 (L0, L1, L3 differ) | L1, L2, L4 | 0 / 0 / 0 / 0 / 0 / 0 | 984.321 / 844.841 | 101 |
| Direct `105f3239` | Mold | 18/18 | None | 0 / 0 / 0 / 0 / 0 / 0 | 260.159 / 542.651 | 0 |
| B+A with finisher certification | Manifold | 12/12 | None | 0 / 0 / 0 / 0 / 0 / 0 | 986.873 / 844.841 | 101 |
| B+A with finisher certification | Mold | 18/18 | None | 0 / 0 / 0 / 0 / 0 / 0 | 260.159 / 542.651 | 0 |

Posted zero checks are engaged fed-link distance, wrong-direction distance, rapid collisions, entry violations, omitted cut chords, and omitted entry chords, in that order. Both finisher-certified schedules preserve the full level files, including terminal retracts, and reproduce the published post results. The independent scorer returned 0 for both, and all four independent zero checks reproduced. Manifold L2 retained the separate 0.158493 mm unrecorded over-normal measurement.

## Kernel finisher

First-failed-check counts appear in the order over-normal engagement, wrong side, stay-down refused, outside target, and no live target. Values are claimed → reproduced. Areas are in mm². The regenerated R/64 scoring used the fixed masks from the prior differential and the freshly evaluated certified paths.

| Window | Floor chords | First failed checks | Appended | Predicted reduction | Fixed residue before and after |
| --- | --- | --- | --- | --- | --- |
| Manifold L2 window 1 | 28 → 28 | 14 / 1 / 13 / 0 / 0 → 14 / 1 / 13 / 0 / 0 | 0 → 0 | 6.099 → 6.099 | 14.001 → 14.001 |
| Manifold L2 window 2 | 14 → 14 | 1 / 0 / 7 / 0 / 6 → 1 / 0 / 7 / 0 / 6 | 0 → 0 | 1.264 → 1.264 | 11.206 → 11.206 |
| Mold L11 pinch | 193 → 193 | 93 / 39 / 33 / 22 / 6 → 93 / 39 / 33 / 22 / 6 | 0 → 0 | 51.545 → 51.545 | 83.259 → 83.259 |

| Level | B+A before and certified after, claimed → reproduced | Frozen kernel alone, claimed → reproduced |
| --- | --- | --- |
| Manifold L2 | 224.578 → 224.578 | 184.535 → 184.535 |
| Mold L11 | 344.962 → 344.962 | 170.886 → 170.886 |

Fixed-mask frozen-kernel residue was 0.000 mm² in all three windows. First over-normal witnesses were 55.0°, 58.5°, and 51.5° against 50.1303°.

## Split stop trace

The eight numeric columns show claimed → reproduced. Refusals are per attempted roll-in arc. The trace and uninstrumented controls agree on all seven raw path arrays and all non-timing JSON fields.

| Window | Area (mm²) | Starts reaching body | Centre domain | Protected capsule | Uncleared endpoint | Stay-down | Load | Prior crossing |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Manifold L2 window 1 | 14.001 → 14.001 | 0/11 → 0/11 | 32 → 32 | 0 → 0 | 0 → 0 | 0 → 0 | 1 → 1 | 0 → 0 |
| Manifold L2 window 2 | 11.206 → 11.206 | 0/5 → 0/5 | 13 → 13 | 0 → 0 | 0 → 0 | 0 → 0 | 2 → 2 | 0 → 0 |
| e base lower | 1.811 → 1.811 | 0/13 → 0/13 | 39 → 39 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 |
| e base upper | 0.782 → 0.782 | 0/15 → 0/15 | 40 → 40 | 0 → 0 | 6 → 6 | 0 → 0 | 0 → 0 | 0 → 0 |
| o base lower | 3.217 → 3.217 | 0/20 → 0/20 | 60 → 60 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 |
| o base upper | 0.193 → 0.193 | 0/25 → 0/25 | 70 → 70 | 0 → 0 | 5 → 5 | 0 → 0 | 0 → 0 | 0 → 0 |
| e wall-minus lower | 17.394 → 17.394 | 0/918 → 0/918 | 2,671 → 2,671 | 0 → 0 | 89 → 89 | 2 → 2 | 2 → 2 | 0 → 0 |
| e wall-minus upper | 12.454 → 12.454 | 0/172 → 0/172 | 461 → 461 | 0 → 0 | 61 → 61 | 0 → 0 | 6 → 6 | 0 → 0 |
| o wall-minus lower | 19.837 → 19.837 | 0/92 → 0/92 | 257 → 257 | 3 → 3 | 17 → 17 | 0 → 0 | 0 → 0 | 0 → 0 |
| o wall-minus upper | 6.908 → 6.908 | 0/92 → 0/92 | 261 → 261 | 1 → 1 | 12 → 12 | 2 → 2 | 0 → 0 | 2 → 2 |

All 11 measured roll-in refusals were 51.0° right and 0.0° left against 50.1303°. A separate segment-to-cell distance calculation put the refused cutter sweeps 0.202–1.172 mm outside their masks. For both Manifold windows the longest geometry-only prefixes were seven chords (2.603 and 2.471 mm). The longest loaded prefixes were three and four chords (1.059 and 1.412 mm).

## Source diff evidence

The numeric grep checked both added and removed lines of `09d1fdeb..105f3239` under `cam/spikes/s5-front/src`. The coordinate grep checked additions and found the five unit-test lines and the arc parameter table. The depth checks compare the current floor to the live level depth with an epsilon. The only level index read by the added code is formatted into diagnostic output. `git diff --check` passed.

Evidence files include [path hashes](after-path-comparison.tsv), [replay summary](summary.log), [trace controls](window-stop/control-comparison.tsv), [load chord locations](window-stop/failed-angle-chords.csv), [independent capsule distances](window-stop/capsule-distance.tsv), and [coordinate grep](coordinate-grep.txt).
