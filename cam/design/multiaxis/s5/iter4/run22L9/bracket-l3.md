# Bracket L3 wall wobble

In the 22L9 posted sequence, the recurring zigzag was on pass 10, a Wall-family tracker lap. Pass 11 was Poisson and ran within roughly 0.33 mm of the straight wall offset. Pass 12 was the final exact wall lap. The latter two crossed the earlier cutter footprint and replay measured positive removal on each. On the baseline, pass 11 removed 52.857 mm² and pass 12 removed 44.763 mm². [Heading ledger](bracket-l3-headings.csv)

The Wall lap's selected level stayed fixed. On the straight edge the accepted local level oscillated because every accepted lowered chord prompted immediate recovery. The deeper offer then failed scheduled load and the fallback stepped below the last accepted level. In the steady part of the baseline oscillation, the centre moved between X 119.3738 and X 119.4567 mm on successive 0.75 mm wall-parallel steps. The first trace recorded 58 scheduled-load reductions across the lap. The Poisson pass had four geometry reductions near its ends, and the exact wall lap was straight along this edge.

The tracker now recognizes a high-low-high sequence in accepted levels. When the next deeper offer fails section or scheduled load, it tries the current level before lowering again. The hold continues while it certifies and recovery stays blocked. In L3 the fallback held 0.276 in the intrinsic chart after the 0.290 offer refused. Each selected chord still uses the same geometric and chronological certificates. [Tracker implementation](../../../../../spikes/s5-front/src/plan/wavefront/level_track.rs)

| L3 measurement | Baseline | Hold current level |
| --- | ---: | ---: |
| Affected lap, straight-wall cutting mm | 79.983 | 79.578 |
| Across-wall heading reversals | 91 | 1 |
| Across-wall heading reversals per metre | 1,137.736 | 12.566 |
| Full evaluator in-cut reversals per metre, whole level | 0 | 0 |
| Reachable residue mm² | 0 | 0 |
| Final slivers | 0 | 0 |
| Wall length over tolerance mm | 0 | 0 |

The across-wall metric counts a sign change in the transverse component of two consecutive cutting headings. Both endpoints project onto the straight wall offset within one cutter radius, and both headings must be at least one degree off tangent. This diagnostic captures the small alternating yaw that lies below the evaluator's 148° reversal threshold. Passes 11 and 12 each have zero reversals by this transverse metric in both runs. [Heading calculation](wall-heading.py)

The first trial held after any load refusal and removed the visible L3 oscillation. It also increased Manifold L0 residue by 121.219 mm². The retained repeated-cycle rule reproduced all Manifold paths. It changed Bracket L3–L5 and Mold L3 and L11. The final independent replay matched baseline reachable residue and sliver counts on all 37 levels, and scheduling omitted zero cuts or entries. [Whole-fixture stock recheck](bracket-fix-stock-recheck.csv)

All seven Bracket levels passed production camcheck and the six zero gates. The strict audit decoded all 19,498 nondegenerate source cuts, including 197 certified removal-free fed aliases. L3 posted 39.444 / 12.180 s exact-stop cut/non-cut and replayed 28.361 / 12.113 s blended, with 9 scheduled lifts. The focused release planner suite passed 44 tests with one existing ignore. [Production posting receipts](bracket-fix-posting.csv)
