# How many one-way passes do open steps need?

The bracket's two levels need at least **128** straight strokes under the 1.2 mm width and 3 mm depth limits below. With the width capped at 0.9 mm the minimum is **170**. The [posted depth-first paths](../depth-width/open-shoulders.md) already meet both counts. The independently oriented 4 mm cutter coupon also reaches its minimum of 49. Further gains on these jobs would have to come from other changes, such as shorter returns or leaving this family of through cuts.

This is a separate question from the [alternating-stroke experiment](README.md). Here every stroke starts in air, travels in the same direction and returns clear. Consider an extruded, open staircase with no obstructions. Measure X inward from air and positive depth down from the initial surface. Assume an upright flat cutter with enough flute length, a fixed maximum one-sided width W no greater than the radius, and a maximum fresh axial span A. The width must hold at every depth. The objective counts full strokes, irrespective of link length. No slotting, material-dependent feed, contact-area limit, partial strokes, simultaneous rotation or controller timing is modeled.

## Rule

A stroke ending at inward cutting edge q and depth d clears the rectangle from the origin through (q, d), including work already done. A legal stroke stays inside the target and adds fresh material only within the last W of width and last A of depth. Equivalently, the two points (q − W, d) and (q, d − A) must already be covered when their coordinates are positive. This follows because every cleared section extends to the open side and up to the top. It says nothing about the actual stock of a closed pocket or an interrupted cut.

For a wide region B reaching shallow depth h and its narrower region b reaching depth H, define

| Count | Definition |
| --- | --- |
| m, j | ceil(B/W), ceil(b/W) |
| k, n | ceil(h/A), ceil(H/A) |

The minimum is **j × n + (m − j) × k**, plus one stroke exactly when **both** splits round up separately. That happens when j + ceil((B − b)/W) > m and k + ceil((H − h)/A) > n.

For example, at W = 1.2 and A = 3, a section 1.8 mm wide and 2 mm deep with its outer 0.6 mm extending to 3 mm takes two passes. The first takes 0.6 × 3 and the second takes 1.2 × 2. Taking the largest immediately available bite of 1.2 × 2 first leaves two separate strips. On a 2.4 × 4 section with its outer 1.8 reaching 5, both splits round up. Five passes suffice. Separate horizontal and vertical partitions each need six.

### Why a shorter sequence is impossible

Place the first probe just inside the material and space probes slightly **more** than W apart in X and A apart in depth. Choose the extra distance small enough that j columns fit the narrow region and m the wide one, k rows fit the shallow region and n the deep one. Every probe must be freshly cut once and no stroke can take two. This gives the base count.

When both splits round up, the outer extension B − b is strictly greater than (m − j)W. Leave the first j columns in place, put an extra column just past b, then place m − j more at the usual spacing. Do the same past depth h. Ignore the extra column and row for now. Remove the probe at the intersection of the last of the first j columns and the last of the first k rows. Replace it with two probes, one shifted into the extra column and one into the extra row. Each remains separated from every other retained probe in at least one coordinate. A single stroke taking both new probes would cut beyond b and below h at once, outside the target. The extra stroke is unavoidable, including when m = j or k = n.

### How to reach that count

When the width split fits, clear the narrow portion to full depth then clear the wide remainder. Otherwise start with j − 1 full-width strips to full depth. Clear the remaining shallow region, then deepen the last narrow strip. This costs (j − 1)n + (m − j + 1)k + ceil((H − h)/A) strokes. It meets the bound including any extra stroke. The [constructor](shoulders.py) returns cutting edges, not machine paths.

## Generalization to any number of terraces

Start with the edges of all required steps. Include each X edge minus successive multiples of W, and each depth minus successive multiples of A, retaining positive values. Include zero for the proof. Round each original stroke edge and depth **down** to the nearest retained coordinates. Rounding up can make the first bite too large. Drop passes that now remove nothing.

Every target corner remains covered because its coordinates were retained, and decreasing coordinates keeps strokes within the staircase. For a rounded edge q′ > W, q′ − W is itself a retained coordinate. The original prerequisite (q − W, d) was covered by some earlier stroke, whose rounded coordinates still reach (q′ − W, d′). The depth argument is identical. Thus a minimum-count sequence exists on this finite grid even if the original choices were continuous. This result does not preserve distance, cycle time or engagement outside the two stated limits.

The search keeps only the maximal feasible next corners. Taking a feasible larger rectangle clears at least as much, so no later prerequisite becomes harder. The remaining search can still be exponential. A budget refusal supplies no count.

## Independent check

The reference enumerates every integral advance on each depth slice, with no corner or dominance pruning. The two-shelf construction and corner search both matched it on 285 sections at 0.6 mm lateral and 1 mm depth increments, including 25 rectangles. A greedy rule maximizing current volume then preferring the deeper tip took extra strokes in 17 cases. The reference visited 74,016 distinct states summed over the cases. Corner search visited 2,346. On 252 additional comparisons across three to five distinct widths, including interchanged width and depth limits, both searches also agreed. The greedy rule lost on 34. These counts describe the enumerated set only.

The [tests](test_shoulders.py) independently partition every constructed plan at its edges to check fresh width, depth and coverage. Run from this directory with `python3 -B -m unittest test_shoulders`. Run `python3 -B shoulders.py` for all 285 results. The bracket inputs use the effective widths 31.6484 and 11.6485 mm in the decoded section, and depths 9.8 and 16.8 mm below the faced surface. The other coupon uses widths 21.8 and 9.8 mm and depths 5.1 and 8.55 mm. Here the model only checks their stroke counts. The existing paths have their own stock and motion evidence.
