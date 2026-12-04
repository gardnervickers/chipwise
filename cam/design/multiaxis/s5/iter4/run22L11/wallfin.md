# Wall-finisher handoffs

The 17 events are level-wide fallback calls. Each call can receive several disconnected pieces of stock. The active-component loop first gives the tracker its component attempts and can switch a stalled component to wavefront if its reachable stock misses the regional coverage floor or the level still has no cut. When the active-component loop ends, the tracker mode has a separate wall-stock gate. It counts live residue reachable within one cutter radius of the legal centre domain, with points in exact-fit cavities excluded. A nonempty wall scope below 90% coverage of its initial reachable stock calls the default finisher. Every recorded wall call passed that gate, following the exact-wall refusal shown in the ledger or the general exhaustion notice at Mold L15.

Eight calls reported that the candidate start station failed the swept-clear approach check. Four reported that the split wall span exhausted its certified approaches from cleared stock. Four reported a wall candidate with insufficient sustained right-side cutting. Mold L15 recorded the wall coverage gate with the general exhaustion notice.

The area and bounds describe each frozen planning mask immediately before the finisher. Pieces use edge-connected planning cells. The largest piece is identified by its cell area. The piece ledger also shows perimeter and twice area divided by perimeter, a strip-width proxy for elongated pieces. Wavefront overlap measures intersection with any earlier regional wavefront handoff on the same level.

Both offline arms rebuild incoming stock from the same frozen chronological path before each measured level. They keep the individual planner's roughing logic and skip the dedicated default finisher, tracker-to-wavefront switches and final empty-level replacement. Each evaluator scores reachable residue using its own raster. Evaluator cell centres and wall-thickness midpoints are mapped to the same frozen planning mask for all three arms. Slivers are the evaluator's edge-connected thin components that intersect that mask. Each such component counts once within the call, with only its in-mask cells contributing sliver area. The original plurality-assignment count remains in the comparison ledger as `baseline_assigned_slivers`.

| Sample | Comparison | Slivers | Residue mm² | Wall over tolerance mm |
| --- | --- | ---: | ---: | ---: |
| Mold | 22L10 with default finisher | 258 | 92.522 | 228.737 |
| Mold | Tracker only | 426 | 81.703 | 578.332 |
| Mold | Wavefront only | 448 | 73.854 | 547.451 |
| Manifold | 22L10 with default finisher | 448 | 969.223 | 288.267 |
| Manifold | Tracker only | 22 | 1949.643 | 1464.951 |
| Manifold | Wavefront only | 52 | 1853.156 | 1693.641 |

| Level | Terminal tracker evidence | Pieces | Handoff mm² | 22L10 residue mm² | Tracker residue mm² | Wavefront residue mm² |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Mold L0 | no swept-clear station on the wall approach | 1 | 35.991 | 32.414 | 7.172 | 10.714 |
| Mold L1 | no swept-clear station on the wall approach | 1 | 45.773 | 42.003 | 21.182 | 9.791 |
| Mold L4 | no swept-clear station on the wall approach | 72 | 13.904 | 10.819 | 10.819 | 10.819 |
| Mold L10 | wall span has no certified approach from cleared stock | 1 | 8.965 | 2.707 | 2.707 | 2.707 |
| Mold L14 | wall span has no certified approach from cleared stock | 52 | 6.680 | 3.788 | 3.788 | 3.788 |
| Mold L15 | reachable wall stock remained after the tracker exhausted its offers | 96 | 2.294 | 0.791 | 0.791 | 0.791 |
| Mold L17 | no swept-clear station on the wall approach | 6 | 70.866 | 0.000 | 35.244 | 35.244 |
| Manifold L2 | wall span has no certified approach from cleared stock | 19 | 276.609 | 229.008 | 269.895 | 268.260 |
| Manifold L3 | wall span has no certified approach from cleared stock | 18 | 275.792 | 226.503 | 269.077 | 267.495 |
| Manifold L4 | candidate had no sustained right-side cutting | 2 | 27.475 | 25.515 | 25.734 | 25.031 |
| Manifold L5 | candidate had no sustained right-side cutting | 16 | 216.756 | 157.113 | 214.154 | 211.975 |
| Manifold L6 | candidate had no sustained right-side cutting | 17 | 214.805 | 165.735 | 212.159 | 211.263 |
| Manifold L7 | candidate had no sustained right-side cutting | 19 | 211.755 | 165.349 | 209.136 | 209.136 |
| Manifold L8 | no swept-clear station on the wall approach | 6 | 221.977 | 0.000 | 190.318 | 143.042 |
| Manifold L9 | no swept-clear station on the wall approach | 7 | 216.545 | 0.000 | 186.390 | 172.318 |
| Manifold L10 | no swept-clear station on the wall approach | 7 | 216.545 | 0.000 | 186.390 | 172.318 |
| Manifold L11 | no swept-clear station on the wall approach | 7 | 216.545 | 0.000 | 186.390 | 172.318 |

The two worst Manifold calls are ranked by baseline residual area within the frozen mask.

- Manifold L2 retained 229.008 mm² of reachable material after 22L10. [Comparison](manifold-l2-wallfin.png)
- Manifold L3 retained 226.503 mm² of reachable material after 22L10. [Comparison](manifold-l3-wallfin.png)

[Per-call area, shape and replay results](wallfin-regions.csv) · [Connected-piece geometry](wallfin-pieces.csv)
