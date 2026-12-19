# When does a preparatory pass save a roughing stroke?

For one-way strokes on open steps, the [minimum-pass study](shoulders.md) gives a direct construction for two shelves and a bounded search for more levels.

**Try more pass depths before building a longer-horizon planner.** An open 7 × 5 mm shoulder gave a convincing counterexample to immediate removal per second. Planning to completion saved a stroke and 22% of modeled motion time. Halving the depth increment let a strictly local volume-first rule save the same stroke. Neither held-out profile needed lookahead to reach the best stroke count. The measurements bound the opportunity in a finite family of through cuts. They give no estimate of production cycle-time improvement.

[All plans and costs](plans.csv) · [Rectangular screen](matrix.csv) · [Stock replay](replay.csv) · [Search](study.py) · [Kernel witness at 368c3d6c7](https://github.com/gardnervickers/chipwise/blob/368c3d6c7d828f1cb95fe006b45daca187b70f60/crates/chipwise/examples/roughing_horizon/main.rs) · [Focused tests](test_study.py)

## What changed the decision

In the table, times include approach, cutting, air, all cleanup and return. Both sides of a comparison use exactly the same centers and depths. “Single” takes the faster complete program among shallow-only and one-sided-only searches. “Slot + side” permits both in any order. “Deepest” takes the most material now, breaking ties by deepest tip, shortest immediate time and then least X. “Two” commits only the first stroke of the highest immediate two-stroke removal rate. “Best” minimizes total time over all complete sequences. These are seconds on the 1 mm grid with a 14.5 mm² side-contact ceiling.

| Profile | Single | Slot + side | Rate now | Deepest | Two | Best |
|---|---:|---:|---:|---:|---:|---:|
| Cutter-width slot | 13.040 | 13.040 | 13.040 | 13.040 | 13.040 | 13.040 |
| 9 × 4 channel | 25.996 | 19.524 | 17.019 | 17.019 | 17.037 | 16.984 |
| Channel with shelf | 25.974 | 19.489 | 16.954 | 16.954 | 16.979 | 16.954 |
| 6 × 4 open shoulder | 13.040 | 10.557 | 10.502 | 10.502 | 10.491 | 10.491 |
| Stepped shoulder | 13.144 | 13.144 | 13.207 | 13.207 | 13.183 | 13.139 |
| 7 × 5 open shoulder | 17.075 | 17.022 | 17.011 | 17.011 | 16.979 | **13.227** |
| Narrow recess | 19.578 | 16.970 | 17.079 | 17.079 | 17.061 | 13.216 |
| Held-out terrace | 23.419 | 19.556 | 19.531 | 19.531 | 19.556 | 19.513 |
| Held-out stair | 13.173 | 13.173 | 13.177 | 13.177 | 13.177 | 13.172 |

The 7 × 5 shoulder came from screening 120 rectangular cases. On it, rate and best both begin at X2, depth 2. The rate chooser stays at X2 and descends to 4, removing another 10 mm² in section. It eventually needs five strokes removing 10, 10, 6, 8 and **1** mm². The optimum accepts **9** mm² on stroke two at X0, depth 5. That is a one-sided 3 mm tall cut along the entire 24 mm length. Two strokes at X4, depths 3 and 5, then take 8 mm² each. Both sequences remove 840 mm³. The extra traverse costs 3.2 s and the net extra rapid time is 0.583 s. Cutting length 8 mm or rapids of 1200 or 6000 mm/min separately preserve the ranking. Forbidding deep one-sided cuts costs two strokes here.

### The effect is sensitive to the offered depths

| 7 × 5 shoulder, 14.5 mm² | Rate now | Deepest | Two | Best |
|---|---:|---:|---:|---:|
| Whole mm | 17.011 | 17.011 | 16.979 | 13.227 |
| Half-mm X only | 19.546 | 19.546 | 16.979 | 13.226 |
| Half-mm depth only | 16.997 | **13.205** | 17.033 | 13.141 |
| Both half-mm | 16.997 | **13.205** | 17.033 | 13.135 |

With both refinements Deepest chooses X1 at depths 2.5 and 5, then X4 at depths 3 and 5. It spends just 0.071 s more than Best. Even forbidding deep one-sided cuts gives 13.192 s via mixed contact. At a 16.5 mm² ceiling the coarse advantage also vanishes under joint refinement, from 16.986 vs 13.138 s to 13.177 vs 13.105 s. The latter optimum peaks at 16.453 mm², close to that limit. Different stock or compliance could matter.

The screen crosses closed widths 6–10 and open widths 3–7 with depths 3–5 mm and ceilings 11, 13, 14.5 and 16.5 mm². Best saved over 1% against Rate now in **27/120**. Give volume-first the fastest continuation among all ties for most immediate volume at each step and just **2/120** beat both that generous control and Rate now by over 1%. Both were the 7 × 5 shoulder above. A tie oracle uses future knowledge. The local Deepest rule alone still gave up over 1% in 32/120. Taking the better of Rate now and Deepest left 27/120. Two improved on Rate now by over 1% in 17/120, but still lost over 1% to Best in 11/120. The narrow recess shows why tie handling matters. Starting the first slot beside the wall instead of near the center saves a pass for the same immediate volume. No broad conclusion about practical tie-breaking follows.

## Experiment boundary

- The input specifies a prismatic rough surface, already offset for retained wall and floor stock. For example, assign 0.20 mm of the protected material at each wall and floor to finish allowance. Nothing may enter that protected envelope. No allowance changes across methods. Each profile digit gives depth below the stock top over one millimeter of X. The blank extends 2 mm below the deepest floor and 2 mm past each wall. An open left edge ends at X0.
- Use a Ø6 flat tool with 8 mm flute and 10 mm stickout, vertical axis only. Both through ends are open. Indexing is zero throughout. Alternate feed directions at 600 mm/min, starting 4 mm before and finishing 4 mm beyond the blank. Reposition directly in XZ at these clear ends at 3000 mm/min. Start and finish at the near end, centered, Z+2. An odd pass count requires an extra return over the top. No acceleration, spindle transient, clamp or holder model.
- Each available stroke is a fixed rectangle in X and depth extruded along Y. The search covers the union of all such rectangles with no entry into a protected strip. Every aligned center, including partial overhangs, and every aligned depth through the shallowest floor under the tool is offered. A layer's intended region is accessible exactly where its connected width is at least 6 mm or it meets an open edge. The 5 mm wide bottom of the narrow recess is geometrically blocked over 1 mm depth, leaving 120 mm³. The other eight profiles have no blocked material. A process refusal still counts as a refusal even when geometry permits access.
- In steady straight translation only the leading semicircle meets fresh material. Integrate its arc over the newly covered strips. A strip from a to b relative to the center and height h contributes `3h [acos(a/3) − acos(b/3)]`. Entry and exit can only shorten that contact, and the 8 and 24 mm extrusions admit full steady contact. This geometric ceiling is an experimental constraint. It does not model cutting forces, end loads, deflection, chatter or tool life. “Side” means all fresh material is on one lateral half of the tool, “slot” means full width across its fresh height, and “mixed” is the remainder. This study cannot establish an advantage for axial plunging or tilted cuts.
- The finite set-cover search memoizes outstanding target strips by depth, last stroke, end parity and any policy restriction. Every edge makes progress. One-step scores include incoming transfer and the entire feed traverse. Program cost also charges the final return. Except Deepest, rate and volume policies get the fastest continuation among ties. Shallow limits the fresh axial span to 1 mm. The `starter` control allows full slots followed by one-sided strokes. `no_mixed` permits any interleaving. `no_deep_side` limits only one-sided strokes to 1 mm fresh span.
- Refined exact searches stop at four strokes. An extra stroke alone makes five traverses cost at least 16 s, higher than every reported refined optimum. A blank with bound 4 means no completion in four. A blank without a bound means the policy failed. Greedy choices never see that bound. Search budget exhaustion aborts the experiment. The jointly refined 14.5 case cached 76,236 route states for Best against five for Deepest.

## Independent checks and next test

At `e39800f60`, the [replay driver](replay.py) checked 162 complete policy results, 106 distinct case/plan pairs, on both 0.125 and 0.0625 mm stock grids. Each starts from a fresh Chipwise box snapshot. The full toolpath, including rapids, went through both chronological engagement and contact commits. The material fingerprints agreed. All 20,649,984 independent 0.25 mm occupancy witnesses agreed with the width test and retained envelope. No unexpected contacts or unresolved engaged cylindrical bands occurred. Across 1,072 stroke checks the largest peak-area difference was 0.0072 mm² at reported precision, using 144 angles, 0.125 mm axial spacing and 0.5 mm travel spacing. Clocks agreed to 1 µs. The broader matrix is analytic only. These checks do not qualify machine motion, posting, release or physical cutting.

[Automated tool sequence selection for free-form pockets](https://www.sciencedirect.com/science/article/abs/pii/S0010448503001374) searches a graph of machining states across cutters. Here the cutter stays fixed and the decision is the next complete stroke. [Merdol and Altintas on virtual cutting](https://doi.org/10.1016/j.ijmachtools.2008.03.004) connect engagement to mechanics and feed constraints, which explains why geometric contact alone cannot establish a speedup. Chipwise's [open-shoulder study](../depth-width/open-shoulders.md) also separated pass width from order.

For a next test, offer a few width and depth alternatives to the existing strategy and compare complete orders against an edge-start and a center-start greedy route. Use the actual incoming StockView and shared motion chain. Require a repeated gain after resolved entries, turns, tool assembly clearance, engagement and final coverage on unseen non-prismatic inputs before funding general search. No new stock provider, posting behavior or user-facing control is warranted here.

## Reproduce

The experimental Cargo driver is archived at `368c3d6c7`. Use that checkout
for these commands. Its output is research evidence, independent of the live planner.

From the repository root on the stated revision with these research files present, in the project environment, run the following. Python 3.10+ uses only the standard library. Keep assertions enabled.

```sh
nix develop -c cargo build --locked --profile quick -p chipwise --example roughing_horizon
cd docs/research/roughing-horizon
python3 -B -m unittest -v test_study
python3 -B study.py --matrix > /tmp/horizon-matrix.csv
python3 -B study.py --study > /tmp/horizon-plans.csv
RAYON_NUM_THREADS=2 python3 -B replay.py /tmp/horizon-plans.csv ../../../target/quick/examples/roughing_horizon > /tmp/horizon-replay.csv
cmp matrix.csv /tmp/horizon-matrix.csv
cmp plans.csv /tmp/horizon-plans.csv
cmp replay.csv /tmp/horizon-replay.csv
```

To try an unseen stepped shoulder, run `python3 -B study.py --profile 5544322 --open`. Omit `--open` to add a left wall. Plan tokens are center X / positive depth in mm. Use `--nx 2 --nz 2 --max-strokes 4` for a bounded half-mm test. The replay driver accepts the resulting CSV.
