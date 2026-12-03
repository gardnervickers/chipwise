# Run 14a first levels

**Checkpoint A is blocked.** Mold L11 leaves stock between both bay shoulders and the block. Manifold L5 leaves both bridge patches unswept. These are measured results from source checkpoint `1002f328` with Job B merged.

| Level | Posted cycle s | Entry s | Wrong direction mm | Fed-link contact mm | Reachable residue mm² | Lifts | Reversals | Loaded chord crossings | Plan ms |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Mold L11 | 419.06 → 1220.75 → 552.01 | 50.18 → 59.59 → 50.18 | 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 | 170.89 → 419.48 → 681.70 | 109 → 116 → 105 | 39 → 0 → 0 | 99 → 0 → 45 | 3131.13 → 1798.59 → 5655.97 |
| Manifold L5 | 396.79 → 349.23 → 171.50 | 62.93 → 64.02 → 62.93 | 0.000 → 0.000 → 0.000 | 0.000 → 36.119 → 0.000 | 154.79 → 216.76 → 979.44 | 44 → 125 → 39 | 105 → 101 → 43 | 423 → 0 → 33 | 1774.41 → 2068.59 → 1864.63 |

Values run kernel → run 13b → run 14a. Run 13b posted numbers and plan times come from the published run. Its independently evaluated path metrics come from the historical spike rebuilt on the new section dumps.

The existing production replay measures the complete sample path in chronological order. Both replays emitted metrics and failed their omitted-cut assertions. The table reports the two prototype levels.

- Mold L11 misses posted cycle, reachable residue, pocket residue, total residue, plan time, cut omitted after blocked arrival, pattern count, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes.
- Manifold L5 misses reversals, reachable residue, pocket residue, total residue, plan time, cut omitted after blocked arrival, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes.

## Mold L11

The exact offset ran after the guide cuts. The exterior kept 89 certified chains, including three wall chains. The last certified interior potential was 0.977216. The block's long outer corridor sections were cut at the vector offset. The west side still blocks near (50.645, 13.959) at the finishing ceiling, leaving a 640.58 mm² connected shoulder patch in the planner stock. This patch is much larger than the 0.299502 mm neck. The kernel makes no floor traversal of that neck. Two separate slot-end planner gaps measure 17.27 and 17.12 mm².

The post-link pass omitted 279 planned cut chords totaling 113.684 mm after 39 blocked arrivals. The independent and posted columns use the emitted path after that pass. The planner profile allocates 1,834 ms to engagement replay and 2,598 ms to chronological link certification on this measurement.

[Mold L11 before and after](mold/mold-level-11-before-after.png) · [Mold L11 machinist view](mold/machinist-level-11.png)

## Manifold L5

The right and left entry lobes stop at interior potentials 0.764088 and 0.967050. The right lobe certifies two exact wall stretches and the left lobe certifies zero. The right tip hits the finishing ceiling near (56.013, 40.169). The left tip cannot pass a loaded crossing near (21.385, 38.514). The surrounding exterior perimeter reaches the vector wall. The planner reports a 989.76 mm² connected lobe gap.

The kernel clears 17.376 mm² at the south bridge and 26.209 mm² at the north bridge. This candidate clears 0.000 mm² at both.

The post-link pass omitted 54 planned cut chords totaling 26.740 mm. The isolated diagnostic without the posted model saw no loaded crossings. With the model and its omissions, independent replay saw 33 loaded crossings in the pocket prefix. The table uses the chronological run, which starts at the operation's stock top. The 1,865 ms chronological L5 plan includes 584 ms of engagement replay and 779 ms of final link certification. The partial 14a L5 plan took 8,689 ms on its original host and ran the dense pocket fallback.

[Manifold L5 before and after](manifold/manifold-level-5-before-after.png) · [Manifold L5 machinist view](manifold/machinist-level-5.png) · [Bridge readback](manifold/bridge-reach.json)
