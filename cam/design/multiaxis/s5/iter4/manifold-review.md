# Manifold machinist review

Reviewed all twelve Run 11 machinist views and compared them with Run 9. Listed patch areas come from planner replay. Per-level reachable totals come from independent replay.

| Level | Observed path and remaining defect |
| ---: | --- |
| 0 | The entry grows into a rounded rectangular pocket family. The exterior reverts to the dense recessed-edge peels and leaves a 222.28 mm² patch at (51.80, 66.05) when the fallback reaches an uncleared committed cut. Two small circular advances remain at the north end of the narrow slot. Total reachable residue changes from 279.11 to 277.88 mm² and cycle from 144.60 to 145.70 s. |
| 1 | The final path exactly matches Run 9. The north bands are parallel and end at the two shoulders. Short crescents bunch beside the pocket entry. The solver detects a saddle at (44.34, 36.84) before the pocket reverts to the fallback. Independently reachable residue is 5.92 mm² against 2.55 mm² for the kernel. |
| 2 | Both lobe families have short, crowded approaches along their inside edges. The two pocket handoffs fail before a field lap. The bridge patches are 108.64 and 101.14 mm². Two circular cuts appear at the north end of the narrow slot. |
| 3 | The narrow slot and exterior use the same families as L2. The pocket flanks still bunch near the tips. A committed-cut stop and the normal engagement ceiling leave 90.02 and 76.09 mm² at the two bridges. |
| 4 | The two one-way slot rails remain. Two 0.520 mm circular cuts work the cap at the north end, with two additional lifts. Both end crescents remain. Reachable residue improves from 27.65 to 26.45 mm² and cycle rises from 13.56 to 14.81 s. |
| 5 | The final path exactly matches Run 9. The entry arcs give way to crowded lobe tips with repeated short feeds and lifts. The outer band has a shallow handoff near the south-east corner. The south and north bridge patches are 93.64 and 92.48 mm². |
| 6 | The final path exactly matches Run 9. The lobe flanks still bunch around the boss. The exterior band enters from the north-west and the two bridge patches measure 86.89 and 79.84 mm². |
| 7 | The emitted path exactly matches Run 9. Only the two pocket lobes cut, with crowded interior ends and uncut bridges of 101.50 and 96.13 mm². Both field handoffs stop before the first accepted lobe lap. |
| 8 | A single 379.98 mm wall wrap starts and ends near the south-east corner. A 4.28 mm loaded tail stays visible at the seam. The old shallow north-side lead is gone. Independent reachable residue stays at zero and cycle rises from 8.64 to 9.39 s. |
| 9 | The same continuous wall wrap and corner tail repeat. Reachable residue stays at zero and cycle rises from 8.75 to 9.49 s. |
| 10 | The same continuous wall wrap and corner tail repeat. Reachable residue stays at zero and cycle rises from 8.85 to 9.60 s. |
| 11 | The same continuous wall wrap and corner tail repeat. Reachable residue stays at zero and cycle rises from 9.13 to 9.87 s. |

The interim harmonic L5 trial left 315.62 mm² independently reachable and scattered short loaded pieces around both entry holes. Rolling back incomplete regions restored the earlier path and its 216.76 mm² of reachable residue. The kernel leaves 154.79 mm². In the exact centre domain the L5 lobe tips are separated by 8.70 mm at both bridges. A continuous centre path across them is illegal. Both bridge patch centres are within the 6 mm cutter radius of either lobe tip, so individually certified tip sweeps can still remove bridge stock. The existing end cuts stop on load and committed crossings before they complete that work.

On L8–11, the 4.28 mm tail starts near (105.96, −2.97) and produces the short-family miss, 58.60° neighbour p95 and 0.733 spacing CV. That variation occurs at the seam between two cutting intervals of the wall outline. The earlier four-corner split and its extra lift disappear after choosing the certified wall contour first.

Independent replay reports zero illegal or protected-overlap chords, uncleared links, left-side cutting and unrecorded normal-ceiling excess across the final levels. The visible defects in the table remain planning or orderliness gate misses.
