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

The 22L11 event ledger names 8 swept-clear station refusals, 4 split-span approach refusals and 4 insufficient right-side cuts. These 16 specific wall refusals plus a generic wall exhaustion make up the 17 finisher calls. The brief's count of 20 does not identify an additional set in the ledger. The probe covers all 56 archived handoffs, including the 39 regional fallbacks, and the outcome ledger includes a subtotal for the 16 specific wall refusals. A Mold L6 handoff from a discarded planning attempt was excluded because it was absent from the final fallback list. [Outcomes by handoff](approach-events.csv) · [Piece outcomes](approach-pieces.csv) · [Counts and areas by scope](approach-outcomes.csv) · [Source ledger](../run22L11/fallback-events.csv)

### Measurement method

The diagnostic joins each handoff to the archived event by sample, level, kind, reason and location. All 56 handoff areas and all 17 finisher piece counts match 22L11. Program fields and scheduled-link receipts match the run 49v merged-base Auto plans on all 30 measured levels. Each event uses its live planning raster immediately before handoff. The area is summed across events, so repeated regional scopes can overlap. A call with several pieces can contribute to more than one outcome count.

For each edge-connected piece the probe runs the merged `bordering_swept_starts` against the chronological floor path. The wall candidate chords follow the existing climb-wound, clipped wall offsets. The search uses each chord's start and the gaps between its intersections with live-cell cutter disks to offer a collinear approach leg and a first removing chord. The unchanged link chooser tests access from the earlier swept point and the final tangent leg against the same scheduled stock and removal-free travel checks. The first chord must also pass the merged continuous engagement proof and the scheduled climb/load test at the existing wall allowance. Both certificates use the stock snapshot through the same cursor and the existing geometry band.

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

## Merged-base plan time and fallback CPU

Each sample was run serially in release build mode for three trials. The planner time is the minimum whole-operation sum of the level timers, including stock preparation, scheduled replay, discarded planning and inter-level transfer. The reference is the minimum of three fresh kernel operation timers from the same host. Both used `RAYON_NUM_THREADS=4`. The tracker reported one active planning thread and the kernel reported four workers. The kernel geometry and paths matched the frozen sections, and all 111 timed tracker level outputs matched the program fields and link receipts of the merged-base verification.

Other processes were active on the shared host. The one-minute loads below cover all six trials per sample. Planning ran with the approach probe off and fallback CPU counters on. Plan time is report-only. The DROP left a single production revision to time.

| Sample | Tracker plan s | Kernel plan s | Tracker / kernel | Regional fallback CPU s | Wall finisher CPU s | Host 1-minute load range |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | 25.466 | 1.950 | 13.06× | 0.000 | 0.000 | 7.35–19.78 |
| Mold | 80.890 | 3.755 | 21.54× | 55.527 | 0.165 | 8.30–27.34 |
| Manifold | 138.529 | 2.927 | 47.33× | 97.543 | 19.766 | 7.34–36.37 |

The earlier same-host 22L11 tracker minima were 43.615 s, 115.095 s and 799.383 s. The three merged-base minima are lower, with different shared-host load in the two runs. [22L11 timing](../run22L11/plan-operations.csv)

Fallback CPU uses thread CPU time from the fastest tracker trial for each sample. Regional timing covers the default component iterations after the switch, including their wall offers and commit/update work. Finisher timing covers the final default wall-finisher call separately. The timers attach to the retained plan and exclude the initial regional entry activation and discarded attempts. The per-level ledger includes the discarded elapsed time and the residue, slivers and wall excess for each level. [Per-level CPU and quality](plan-levels.csv) · [Timing trials](plan-runs.csv) · [Host load](plan-host-load.csv) · [Timing driver](measure_plan_time.py) · [Receipt checks](collect_timing.py)

## Speedup roadmap

The largest fallback costs on the merged base were concentrated on these levels.

| Level | Planner elapsed s | Regional fallback CPU s | Wall finisher CPU s | Residue mm² | Slivers |
| --- | ---: | ---: | ---: | ---: | ---: |
| Mold L12 | 34.634 | 27.760 | 0.000 | 213.680 | 9 |
| Mold L11 | 37.127 | 27.267 | 0.000 | 399.129 | 60 |
| Manifold L3 | 28.431 | 21.486 | 4.638 | 230.256 | 79 |
| Manifold L2 | 27.211 | 21.201 | 3.591 | 232.726 | 87 |
| Manifold L5 | 21.697 | 15.251 | 3.863 | 157.113 | 125 |
| Manifold L6 | 21.585 | 15.316 | 3.744 | 165.735 | 67 |
| Manifold L7 | 17.751 | 12.341 | 3.326 | 165.349 | 126 |
| Manifold L1 | 8.860 | 6.965 | 0.000 | 0.308 | 23 |

The separate stage clocks show where to focus follow-up profiling. Stage elapsed time can overlap the fallback CPU above. Posting routing is the planner's pre-export schedule assembly.

| Stage elapsed s | Bracket | Mold | Manifold |
| --- | ---: | ---: | ---: |
| Engagement replay | 8.968 | 23.924 | 19.523 |
| Geometry and certificate checks | 0.536 | 1.915 | 2.840 |
| Fields | 0.142 | 0.431 | 0.777 |
| Posting route selection | 0.507 | 4.396 | 5.035 |
| Posting cut replay | 0.177 | 1.098 | 0.459 |
| Posting entry | 0.200 | 1.944 | 4.373 |

Separate the default regional work from tracker replay when profiling Mold L11/L12 and Manifold L2/L3. The final wall finisher still merits its own profile on the costly Manifold levels. Bracket records zero regional or wall-finisher fallback CPU, so its timing follow-up belongs in engagement replay and schedule assembly. [Stage ledger](plan-stage-costs.csv)
