# S5 run 22L12

**DROP.** The measured search certified a removal-free tangent approach and first cut for **0 of 2,279.276 mm²** across the 17 wall-finisher calls. Earlier floor sweeps bordered 2,263.632 mm² (99.31%). Clearance for the approach was the limiting factor. The run ended at the read-only measurement on `bcea9cdd`, with Tracker Auto by width, posting mending, bridges and link choice enabled.

## Wall approaches

| Outcome | Wall-finisher pieces | Wall-finisher mm² | Regional fallback pieces | Regional fallback mm² |
| --- | ---: | ---: | ---: | ---: |
| Reachable, first chord certified | 0 | 0.000 | 0 | 0.000 |
| No bordering sweep | 53 | 15.645 | 13 | 669.560 |
| No centre-domain legal offer | 134 | 50.449 | 18 | 25.594 |
| Protected clearance refused | 42 | 0.369 | 15 | 0.149 |
| Removal-free reach refused | 118 | 2,212.813 | 56 | 13,006.283 |
| Reached, first chord over load | 0 | 0.000 | 0 | 0.000 |
| Reached, first chord failed climb | 0 | 0.000 | 0 | 0.000 |
| Reached, first chord unresolved | 0 | 0.000 | 0 | 0.000 |
| **Total** | **347** | **2,279.276** | **102** | **13,701.586** |

| Wall-finisher scope | Calls | Pieces with bordering sweep | Area with bordering sweep mm² | Reachable mm² | Total mm² |
| --- | ---: | ---: | ---: | ---: | ---: |
| Mold | 7 | 176 / 229 | 168.829 | 0.000 | 184.474 |
| Manifold | 10 | 118 / 118 | 2,094.803 | 0.000 | 2,094.803 |

The 22L11 event ledger names 8 swept-clear station refusals, 4 split-span approach refusals and 4 insufficient right-side cuts. These 16 specific wall refusals plus a generic wall exhaustion make up the 17 finisher calls. The brief's count of 20 does not identify an additional set in the ledger. The probe covers all 56 archived handoffs, including the 39 regional fallbacks, and the outcome ledger includes a subtotal for the 16 specific wall refusals. A Mold L6 handoff from a discarded planning attempt was excluded because it was absent from the final fallback list. [Piece outcomes](approach-pieces.csv) · [Counts and areas by scope](approach-outcomes.csv) · [Source ledger](../run22L11/fallback-events.csv)

### Measurement method

The diagnostic joins each handoff to the archived event by sample, level, kind, reason and location. All 56 handoff areas and all 17 finisher piece counts match 22L11. Program fields and scheduled-link receipts match the run 49v merged-base Auto plans on all 30 measured levels. Each event uses its live planning raster immediately before handoff. The area is summed across events, so repeated regional scopes can overlap.

For each edge-connected piece the probe runs the merged `bordering_swept_starts` against the chronological floor path. The wall candidate chords follow the existing climb-wound, clipped wall offsets. The search uses each chord's start and the gaps between its intersections with live-cell cutter disks to offer a collinear approach leg and a first removing chord. The unchanged link chooser tests access from the earlier swept point and the final tangent leg against the same scheduled stock and removal-free travel checks. The first chord must also pass the merged continuous engagement proof and the scheduled climb/load test at the existing wall allowance. No additional geometry band was introduced.

The area credits the entire connected piece if one offer succeeds, which favors continuation at the drop threshold. Each piece keeps its furthest certified stage. The domain bucket includes pieces for which the probe found no legal test chord touching live stock. The stock bucket includes a blocked tangent leg or the chooser returning no certified route after the geometry checks. This is a census of the tested straight tangent offers on the baseline handoffs. It leaves open other ways to machine the wall, including approaches that remove stock while establishing the tangent. [Read-only diagnostic patch](measurement.patch) · [Replay driver](replay_measurement.sh) · [Ledger checks](collect_approaches.py)

## Merged-base quality and posting

The merged-base verification supplies the strict posted gates. The independently replayed quality and timing-of-motion rows are from the byte-equivalent 22L10 paths. The six zeros are engaged link length, wrong-direction length, rapid contacts, entry violations, omitted cuts and omitted entries. Short passes remove stock over less than three cutter diameters. Lifts show the scheduled count.

| Sample | Camcheck | Strict levels | Six zero gates | Residue mm² | Slivers | Wall excess mm | Shorts | Lifts | Regional / wall / empty fallbacks |
| --- | ---: | ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | 0 | 7/7 | All zero | 38.153 | 7 | 1.042 | 49 | 94 | 0 / 0 / 0 |
| Mold | 0 | 18/18 | All zero | 904.342 | 336 | 652.187 | 194 | 143 | 8 / 7 / 0 |
| Manifold | 0 | 12/12 | All zero | 1,042.453 | 528 | 323.201 | 462 | 156 | 31 / 10 / 0 |

| Sample | Exact-stop cut s | Exact-stop non-cut s | Blended cut s | Blended non-cut s |
| --- | ---: | ---: | ---: | ---: |
| Bracket | 307.420 | 135.125 | 219.735 | 112.019 |
| Mold | 1,045.402 | 237.201 | 388.425 | 221.346 |
| Manifold | 1,330.964 | 415.429 | 501.797 | 405.314 |

[Quality and motion ledgers](../run22L10/whole-operations.csv) · [17 finisher region quality references](../run22L11/wallfin-regions.csv) · [Merged-base gate receipts](../run49-verify/report.md)

The inherited flags-off results are strict coupon posting 62/64, with misses on `u-wall-wedge-60/rotate` and `t-wall-wedge-30/rotate`, and Manifold camcheck exit 101 with 889.246 s posted non-cutting versus 844.841 s for the kernel. These remain the merged-base results. The same verification records strict Tracker Auto posting on 150/168 coupon variants with zero regressions against its preceding candidate. The DROP foreclosed a candidate gate run. [Merged-base coupon and camcheck receipts](../run49-verify/report.md)

The baseline renders show the same paths as the merged-base probe at [Mold L11](../run22L10-paths/mold-l11.png), [Manifold L2](../run22L10-paths/manifold-l2.png) and [Manifold L5](../run22L10-paths/manifold-l5.png).
