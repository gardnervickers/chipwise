# Guided-front adaptive clearing

Status: design frozen 2026-12-05. Benchmark: Classic Adaptive (the FreeCAD
port) on whole parts. This note separates what correctness needs from what is
a choice.

## 1. Problem and semantics

One level of one operation is a problem on a 2D chart (a plane, an indexed
plane, or an unrolled cylinder at one radius; all are isometric to the plane).

Inputs:

- `D`: the legal tool-centre domain (closed set). The part, plus stock to
  leave, plus the tool radius `R`, is already outside `D`.
- `M`: removable material still present at this level. Everything else is
  either cleared (air, earlier cuts) or protected.
- `R`, the target radial width of cut `w*`, and the engagement limit
  `1.25 x` the engagement angle that `w*` gives on a straight front.

Output: an ordered list of motions in the chart, each a cut, a stay-down
link, or a lifted link, plus helix entries and a list of material left with a
reason for each piece.

Model assumptions: flat end of radius `R` in the chart; climb means material
on the right of travel (clockwise spindle); the level is planned alone and
sequentially, so there is no concurrency inside a level. Levels are
independent and may be planned in parallel.

## 2. Correctness requirements (minimal)

- **C1 No gouge.** Every emitted tool centre lies in `D`.
- **C2 Links touch nothing.** On a stay-down link the tool disc meets no
  material in `M` at the time the link runs.
- **C3 Honest accounting.** Material in `M` that the output does not remove
  is reported. Nothing is silently left.
- **C4 Engagement bound.** On cuts, engagement stays at or under 1.25 x
  target, or the stretch is recorded as an exception.
- **C5 Climb only** on cuts.
- **C6 Termination** for every input, without panics.

The mechanism below is one way to meet these. C1 to C3 are also checked
independently by the existing check on the posted path, which stays the
judge. The planner does not certify itself.

## 3. Mechanism (design choices)

### 3.1 Stock as a grid, domain as a distance field

- `M` is a bitmap with cell `c` (default `R/128`, about 0.05 mm for a 12 mm
  tool). Cutting stamps the tool disc into it.
- `D` is a signed distance field on a grid, exact near the boundary.

Two questions are answered from these, and the planner asks nothing else of
the geometry:

- `removal(a, b)`: area of material removed when the disc moves from `a` to
  `b`. Cost depends on `R/c` only, not on how much has been cut.
- `clearance(p)`: distance from `p` to the boundary of `D`.

This pair is the seam for other stock models (a dexel model for 5-axis
later). It is a choice made for speed and generality. Correctness does not
need a grid; Classic answers the same questions with polygon clipping.

### 3.2 Guide curves give topology, engagement control gives the path

After every pass, on a coarse grid (4c):

1. Compute distance to remaining material, `dM`.
2. Extract the **guide curves**: the contour `dM = R + delta` inside `D`
   (`delta` about 0.3 mm). A tool centred on a guide touches nothing. Each
   guide is oriented with material on its right. A guide is closed (a ring
   round a stock island, or round the cleared core of a pocket) or open (ends
   on the boundary of `D`).

A pass follows one guide. At arc length `s` along the guide `g`, with `n` the
unit normal toward material, the tool centre is

    p(s) = g(s) + lambda(s) * n(s),   0 <= lambda

and `lambda(s)` is found by a 1D root search at each step so that
`removal / distance = w*`, subject to:

- the clamp `clearance(p) >= margin` (C1), which makes the last pass in a bay
  slide along the wall and leave the even skin with no separate wall pass;
- a rate limit on `lambda`, which gives a tangential roll-in from free space
  and a roll-out, so passes need no lead arcs;
- the measured engaged arc staying under the 1.25 x limit (C4).

Why this shape: a free heading search (the old kernel) can wander and tangle
because nothing ties it to the front. Precomputed offset rings (the offset
core) cannot see their own cut, so they clip at walls and spike in corners.
Here the guide fixes where the pass goes and in what order things connect,
and the local search only decides how deep to cut. `removal` is monotone in
`lambda`, so the search is a bisection with no tuning of step heuristics.

### 3.3 Spirals where the front is closed

When a pass on a closed guide comes back to its start, the next guide is the
same ring moved in by about `w*`. The tool carries straight on, with `lambda`
ramping from `delta` to `delta + w*`. No link, no lift. Open areas clear as a
spiral in from the stock edge, pockets as a spiral out from the helix.

### 3.4 Open fronts: one-way passes and returns

Climb-only (C5) means an open front is cut one way. The return to the next
start is the shortest path through free space (`dM >= R + delta/2`, inside
`D`), found on the coarse grid, pulled taut and filleted. It runs at link
feed. A lifted link is used only when no free path exists or the free path
takes more than 1.5 x as long ("cut air rather than retract").

Front order: finish the current front before leaving it; then take the front
whose start is quickest to reach.

### 3.5 What is left on purpose

- Material only reachable through a part of `D` narrower than the minimum
  clearing width (default `max(0.5 R, 3 mm)` of free width) is left and
  reported. Cross passes in such a strip would all be short moves.
- A front whose attached material is under 0.5 mm^2 is left and reported.
- A front where no `lambda > 0` keeps engagement under the limit is left and
  reported as engagement-limited.

### 3.6 Entries

A component of `D` that touches free space starts in air. A closed one gets a
helix at the point of greatest clearance, and the helix disc joins the
cleared set.

## 4. Stronger guarantees, kept separate

- **Engagement near-constant, not only bounded.** Property: width of cut
  within about 10% of target away from roll-in, walls and corners. Needs the
  grid fine enough (`w*/c >= 20`). Cost: memory and time grow with `1/c^2`.
- **Determinism.** Same input gives the same bytes on x86_64 and aarch64 at
  any thread count. Needs integer grid arithmetic and no fast-math. Cost:
  none expected; to be tested.

## 5. Safeguards (not correctness)

- Caps on passes per level and steps per pass (C6 backstop).
- Grid size cap, with `c` raised and reported for very large levels.

## 6. Performance model

`removal` costs about `(2R/c)` rows of a few 64-bit words: roughly a
microsecond. A step costs about 8 of them. 70 m of cutting at 0.25 mm steps is
about 2 million queries, a few seconds on one core for the largest part here,
before running levels in parallel. The coarse guide update is about a
millisecond per pass. These are estimates until measured.

## 7. Open questions

- Non-isometric charts (5-axis offset surfaces) need a metric in the march
  and a different `removal`. Not designed here.
- Whether the rate-limited roll-in ever violates C4 on a concave front. The
  1.25 x check catches it; the response (shrink `lambda`) is designed, the
  frequency is unknown.
- Patent position: this is in the same public family as FreeCAD's adaptive
  (engagement-controlled stepping). No legal analysis has been done. It does
  not use backfill moves, trochoidal loops inserted at corners, or
  morphed spirals between boundary curves.
