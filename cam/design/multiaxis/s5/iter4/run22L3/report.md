# S5 run 22L3

## Step 1 · Cause trace

The trace reproduced the 22L2 motion coordinates and kinds, pass and lead tags, gaps, exceptions, and fallbacks exactly on l, n, Bracket L0, and Mold L11. Run the probe with `S5_LEVEL_TRACK=1` and `S5_TRACE_LEVEL_CAUSES=1` to include the per-event attribution in the planner receipts. [Trace driver](trace_causes.py) · [Cause ledger](causes.csv)

A recorded lowering before the first removal is attributed to the start. After that, a load refusal indicates a level too deep, and a direction or geometry refusal is used as a proxy for a converging gap. A skipped stretch inherits the cause at its first chord. A stretch that begins with no new removal or refusal is attributed to a light pass, or to the pass end if it persists through the end. These are decision-time classifications. A geometry refusal can also indicate a domain boundary or failure to project onto the level.

The area estimate counts section residue inside the nominal swept capsule but outside the accepted capsule, before emitting the chord. It deduplicates cells within each leftover stretch. A lowering uses that chord's nominal level and a stretch uses the whole pass's target level. Events can overlap, and a later pass can remove the same material. An unavailable or illegal nominal projection contributes zero area. The estimate is in square millimetres at the floor and does not integrate stock above the floor.

Each cell gives the count and estimated area in mm².

| Case | Event | Too deep | Too shallow | Pass end | Start | Converging gap |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| l | Leftover | 4 / 1.635 | 11 / 35.613 | 5 / 1.995 | 0 / 0 | 14 / 1.705 |
| l | Lowering | 23 / 25.805 | 0 / 0 | 0 / 0 | 0 / 0 | 699 / 0.044 |
| n | Leftover | 0 / 0 | 3 / 0 | 3 / 0 | 1 / 6.513 | 8 / 0.220 |
| n | Lowering | 24 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 1172 / 0.202 |
| Bracket L0 | Leftover | 5 / 5.546 | 51 / 104.396 | 19 / 15.750 | 3 / 2.312 | 11 / 0 |
| Bracket L0 | Lowering | 57 / 50.238 | 0 / 0 | 0 / 0 | 10 / 0 | 7814 / 2.874 |
| Mold L11 | Leftover | 13 / 114.671 | 113 / 46.450 | 41 / 0.791 | 4 / 0.448 | 26 / 6.759 |
| Mold L11 | Lowering | 243 / 52.559 | 0 / 0 | 0 / 0 | 163 / 7.770 | 2587 / 1.793 |
