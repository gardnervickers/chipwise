# S5 run 19b · Mold L11 and Manifold L5

Release at `4605c8c2` with one Rayon worker. Posted metrics use the fresh `s5_after_camcheck` production test executable and the checked-in run 15d posted models. Patched is the default executable mode. Reachable residue uses the frozen dump and the independent compare raster. Operation plan times are the minimum of three single-thread runs. Candidate level times are the minimum recorded for that level across the same three schedules. Kernel level times are from the separate single-level traversal measurements in the dump test. Non-cutting is fed links plus rapids. The zero gates are contact moves / wrong-direction moves / rapid-stock collisions / all omitted source and posted chords. Kernel reconstruction omissions do not apply.

## Mold L11

| Planner | Scope | Cycle s | Cutting s | Non-cutting s | Entries / s | Reachable mm² | Zero gates | Plan s |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Kernel | Operation | 1720.449 | 922.710 | 542.651 | 16 / 255.089 | 350.271 | 0 / 0 / 0 / — | 6.919 |
| Kernel | L11 | 419.056 | 225.280 | 143.595 | 2 / 50.181 | 170.886 | 0 / 0 / 0 / — | 0.983 |
| Patched | Operation | 2591.023 | 2160.259 | 348.619 | 16 / 82.145 | 762.082 | 0 / 0 / 0 / 0 | 12.089 |
| Patched | L11 | 1120.104 | 983.720 | 124.065 | 2 / 12.318 | 419.862 | 0 / 0 / 0 / 0 | 3.682 |
| Wavefront | Operation | 1851.277 | 1607.287 | 156.044 | 16 / 87.946 | 2534.757 | 0 / 0 / 0 / 0 | 50.934 |
| Wavefront | L11 | 393.789 | 346.698 | 34.693 | 2 / 12.398 | 947.417 | 0 / 0 / 0 / 0 | 13.368 |

Both source descents passed the geometry check, at (79.939, 19.939) and (82.066, 52.000) mm. Wavefront reused all 2,404 source chords and posted both ramp groups. It completed 64 Poisson solves in 13.32 ms on the scheduled L11 run. A traced single-level replay reproduced the same stops and gap sizes. The isolated plan times were 3.736 s patched and 13.169 s wavefront, each the minimum of three.

- **Region 0, first exterior stop.** At (117.196, 85.998) mm, the first rejected component reached post-Poisson continuation. The preferred one-way trial was 4.463 mm at isovalue 0.48243194 and 9.5° peak. The 36.000 mm short-front threshold sent it through exact-wall cleanup and the forward merge. Neither produced an accepted pass. The same branch later stopped in the left bay at (46.623, 21.260), where a 28.499 mm trial at isovalue 0.17484084 peaked at 45.0°. The largest planner patch spans the left bay between the circular island and the right block. It measures 917.024 mm² with a representative point at (54.703, 38.859).
- **Region 0, east wall geometry.** The one-way trial at (118.335, 72.561) failed the combined centre-domain or protected-stock chord check. The three isovalues were 0.32526491, 0.16263246 and 0.04065811. The trace reports the combined chord guard.
- **Region 2, oblong pocket.** The 28-chord slot descent replayed. Its 1.530 mm-wide legal centre polygon still had an active component with **zero cleared four-neighbours** on the 1.500 mm field lattice. The component was rejected before a solve at (87.785, 19.678). The 55.934 mm² planner patch is centred near (87.047, 13.922). The separate round bore received its seed from the 2,376-chord descent.

L11 wavefront legacy misses were cycle, reachable/pocket/total residue, plan time and independent replay. The independent clearance witness was one link at (119.817, 22.426) mm. It had zero in-cut reversals, 17 unexcepted tiny moves and 37 same-family crossing pairs. The remaining orderliness misses were pattern count, neighbour parallelism, spacing, untagged passes, heading jumps and short family passes. Patched had one reversal, 71 unexcepted tiny moves and zero same-family crossings. Its other orderliness misses were pattern count, spacing, untagged passes, non-tangent leads, lead radius, heading jumps and short family passes. The kernel, patched and wavefront L11 cuts all have zero posted contact, wrong-direction and rapid-collision events.

The whole wavefront replay wrote its receipt and then failed the test assertion for missing horizontal floor cutting at L4, L5, L7–L10 and L14. Both L11 floor cutting and both entries are present in the receipt.

- Patched left and wavefront right, with pass colours in execution order. [Machinist views](mold/l11-patched-wavefront.png)
- Kernel left and wavefront right. The unreached stock is orange around the bay and oblong slot. [Residue comparison](mold/l11-kernel-wavefront-residue.png)

## Manifold L5

| Planner | Scope | Cycle s | Cutting s | Non-cutting s | Entries / s | Reachable mm² | Zero gates | Plan s |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Kernel | Operation | 2601.596 | 1339.354 | 844.841 | 17 / 417.401 | 954.448 | 0 / 0 / 0 / — | 4.689 |
| Kernel | L5 | 396.790 | 203.031 | 130.832 | 2 / 62.927 | 154.793 | 0 / 0 / 0 / — | 0.616 |
| Patched | Operation | 1843.606 | 1383.100 | 317.079 | 16 / 143.426 | 1492.225 | 0 / 0 / 0 / 27 | 20.225 |
| Patched | L5 | 234.100 | 170.534 | 44.664 | 2 / 18.902 | 207.448 | 0 / 0 / 0 / 27 | 2.725 |
| Wavefront | Operation | — | — | — | — | — | — | Stopped at L5 |
| Wavefront | L5 | — | — | — | — | — | — | Stopped at L5 |

The whole wavefront schedule wrote L0–L4 and stalled while planning L5. A traced single-level run recorded 294 complete repetitions before interruption. A separate bounded single-level run detected 12 exact repetitions at 3.35 s. The bounded whole-schedule rerun found the same repetition while planning L5. Isolated L6 reproduced the same three trial values. There is no complete wavefront L5 output to evaluate or post.

- **Region 0, exterior right wall.** Poisson tracing, open-pass certification and the commit loop repeated the same three 51-point raw contours. The selected trial was the first 7.0° result at isovalue **0.32696014**, length **72.984 mm**. The other two were 0.31304695 at 6.5° / 72.891 mm and 0.33391674 at 7.0° / 72.984 mm. The repeated selected raw contour runs from (108.341, 2.313) to (108.341, 71.685) and bows out to X 108.520. The selected trial exceeds the 36 mm size gate and passes motion certification at a low load. The source updates the stock lattice after commit and repeats the component loop. The identical traces demonstrate unchanged sampled fronts. The current loop has no condition that stops a successful non-wall iteration when its lattice state repeats.
- **Right lobe of the split centre domain, first rejection.** Isovalue 0.33043024 exceeded the normal ceiling of 50.130° at (61.753, 46.975). A full lap at 0.16521512 failed to find certified cleared leads. At 0.04130378 the next candidate certified 18.757 mm at 21.5° but failed short-front continuation at component seed (58.252, 36.141). Both source ramp groups in the frozen input contain 765 chords apiece.
- **Left lobe, closed-front preparation.** Isovalues 0.43272480, 0.21636240 and 0.05409060 all ended with no certified full lap with cleared leads. The final witness is (25.107, 28.856). Several short exterior tips also stopped before the repeated right-wall trial.

Patched’s L5 production replay recorded **27 omitted cut chords (12.892 mm)**. Three failed stock-side or engagement recheck and 24 lacked a certified arrival afterwards. The first was source chord 2757, from (32.743, 48.141) to (32.986, 48.589). The test asserted on the omission count after writing the receipt. Patched L5 legacy misses were reversals, reachable/pocket/total residue, plan time, independent replay and omitted cuts. It had 84 reversals, 241 unexcepted tiny moves, zero same-family crossings and 97 independent planar clearance events. Its L5 orderliness misses also included pattern count, neighbour parallelism, spacing, order monotonicity, untagged passes, heading jumps, short family passes and fed air. The production L5 contact and rapid-collision counts were zero.

- Repeating raw field traces and earlier lobe stop locations. [Trace geometry](manifold/l5-repeated-front.svg)
- Posted kernel comparison supplies the baseline path. Patched appears on the right. [Kernel and patched residue views](manifold/l5-kernel-patched-residue.png)

The raw plans, traces, full replay receipts and level views remain under `target/run19w/{mold,manifold}/`. [Remaining-level checks](remaining-levels.md) · [Reproducers](reproducers.md)
