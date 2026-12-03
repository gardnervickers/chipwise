# S5 run 19i · closed-region integration

The closed-region planner uses dumped wall contours at its original sampling spacing. Smoothed interior fronts retain the full-radius chord check. The focused release planner suite passed 35 tests, with the existing frozen-section test ignored.

All 72 variants completed planning and tagged replay with `run16.py coupon-twins --fronts wavefront`. The table uses independent reachable residue in mm² at nominal scale, dividing the doubled areas by four. The references are the exact-wall results at `57b88c0a` and the closed-region results from run 23. [Exact-wall matrix](report.md) · [Closed-region matrix](../run23-mac/closed.md)

| Coupon | Reference base | Integrated base | Integrated range, 8 variants | Within residue limit |
| --- | ---: | ---: | ---: | ---: |
| a straight band | 0.000 | 0.000 | 0.000 | 8/8 |
| b convex band | 0.000 | 0.000 | 0.000 | 8/8 |
| c round pocket | 0.000 | 0.000 | 0.000 | 8/8 |
| k one-pass skin | 0.000 | 0.000 | 0.000 | 8/8 |
| d off-centre rectangle | 2.188 | 2.136 | 1.863–5.968 | 8/8 |
| e one boss | 787.755 | 787.755 | 784.107–799.673 | 0/8 |
| f two bosses | 45.132 | 44.684 | 40.034–44.684 | 0/8 |
| o boss bridge | 189.686 | 189.686 | 189.686–222.891 | 0/8 |
| r boss-wall corner | 68.810 | 68.810 | 63.185–74.241 | 0/8 |

The 32 a, b, c and k paths and tags match the saved exact-wall receipts. The inherited exceptions include 1.437 mm of unrecorded over-normal engagement on b dump and three uncleared travel chords on k mirror. Protected-stock counts on the −1 µm and dump variants were excluded from acceptance.

All eight d variants meet the run 23 absolute residue, same-family crossing and planar safety checks under the tolerance exception. The mirror leaves 5.968 mm² against the 6.553 mm² absolute limit. Its 3.832 mm² increase over the base exceeds the 1 mm² relative twin tolerance and blocks acceptance. The largest patch is 3.964 mm² at a corner where the planner recorded no certified climb approach from cleared stock. The closed-region reference rebuilt on this host leaves 2.180 mm² on the same mirror. Restoring the former wall-domain reconciliation in a diagnostic build brought the mirror down to 2.127 mm². That reconciliation changes the legal domain before planning, which conflicts with the exact-wall rule. [Run 16 twin tolerances](../run16/coupons.md)

The integrated f base has two same-family crossings, up from one in the reference.
