# Guided-front adaptive clearing

Status: design frozen 2026-12-05; sections 3.2, 3.4, 6 and 7 updated the same
day from what the implementation showed. Benchmark: Classic Adaptive (the FreeCAD
port) on whole parts. This note separates what correctness needs from what is
a choice.

## Continuous Roughing

The [experimental method](src/continuous/mod.rs) shares the level input,
distance field, entry geometry and output motions with Wavefront. The rest
of this document describes Wavefront. The experiment changes three decisions. Before the march, Continuous
labels entry components with an opening at least the minimum round orbit
diameter wide. This preserves entry candidates across thin necks. Once
labelled, cutting guides can follow a narrower channel from existing air.
Only an explicit minimum guide width restricts them further. The actual
entry and each cutting chord still have to fit. See the
[connected feature comparison](../../docs/research/roughing-breadth/README.md)
for the coverage and time tradeoff.

1. **How far to advance.** Distance contours propose a direction and a
   neighborhood. For a chord of unit direction `u` from `a`, project each
   newly swept cell center `p` to the radial coordinate
   `R + cross(u, p - a)` in the cutting plane. Zero is the rightmost rim
   and R is the centerline. Bound the largest coordinate by the smaller
   of the requested width and R. [The march](src/continuous/advance.rs)
   can shorten a bite or roll off before a wall. Entry orbits are separate.
   This is a bound on the represented cells. Finite resolution, chord
   approximation and changing contact make an independent rim replay useful.
2. **How to return.** [Join candidates](src/continuous/join.rs) include the
   incoming direction and the next loaded stroke. Try local roll-offs and
   [longer crossings](src/continuous/join/bridge.rs). Only a middle section
   with enough empty space receives the faster travel feed. The host prices
   the complete proposal with the machine's transfer timing. A return can
   replace the beginning of a cut only if the new sweep covers the material
   that the displaced prefix would have cleared. The search is bounded and
   local. It can still choose a lift.
3. **Which material exists during the choice.** Seed the level from the
   incoming stock section. A [reversible trial](src/bitmap/trial.rs)
   applies candidate sweeps in order and restores just the changed window
   on rejection. An approach cannot use clearance created by a later cut.
   Only accepted motion advances the level. The shared chain still handles
   actual stock, clearance, linking and machine limits. A refused sweep
   invalidates dependent cuts. Independent regions can still proceed.

See the [proposal](../../docs/research/2026-12-15-continuous-roughing.md)
and [independent replay](../../docs/research/continuous-eval/README.md) for
benchmarks, remaining material and failure cases.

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
- the measured width of cut staying under the 1.25 x limit (C4).

The same law governs entry: a pass starts on its guide, where it touches
nothing, and `lambda` grows only as fast as the removal target allows. No
separate rate limit or lead arc is needed. (An earlier fixed roll-in slope
starved short guides and was removed.)

Each engaged run is emitted with a short roll-in from the guide and a
roll-out back to it, so every link starts and ends standing clear of the
stock. A closed lap holds its roll-out until the next pass is known, so a
spiral carries on without stepping out.

The stock grid loses only what the emitted path cuts. A run is emitted
from the first step that removed any material to the last, not only over
the steps engaged enough to count, since the roll-in and roll-out stand
shallower than the march. What a run with no engaged step removed is put
back. Otherwise a ridge too thin to count as engagement, such as the last
of a spiral's centre, is gone from the grid while it stands on the part,
and no later pass is planned for it (#562).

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

Front order: carry on round a closed front; otherwise take the front whose
start is nearest. Round a part with several bays this circulates from bay to
bay, so a link is the short hop to the next bay and not a return along the
pass just cut. (Staying on one front until it was finished made links 24%
longer than Classic's; nearest-start brought them to within 5%.)

Links shorter than 3 mm fold into the following pass as its approach.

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

Where the pocket is too narrow for a round orbit of a quarter of the tool
radius, the entry is a racetrack along the longest clear line through that
point. The caller descends along whichever loop it is given.

Where a spiral stops, its last lap leaves a small wedge where that lap
began. The pass runs on round the same guide until the wedge is cut. This
applies only to a wedge too small to be a pass of its own.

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

## 6. Inputs the caller owns

- **Held stock.** Material present at the level but not this level's to cut
  (a floor level limited to one shelf) is not in `M`, so the caller removes
  tool centres within reach of it from `D`. The kernel never infers it.
- **Link clearance.** How far link routes keep from the boundary of `D`. A
  caller whose own check grows the tool by a margin passes that margin.

## 7. Performance, measured

On the ten reference parts (113 levels) the kernel takes 85 s summed on one
core of a loaded box, against 302 s for the FreeCAD driver. Per level the
time splits between the march, the coarse distance update, guide extraction
and link search, in that order. The distance update is windowed to what a
pass changed; a step counts only the crescent it adds. Levels are
independent and are not yet planned in parallel.

## 8. Open questions

- Non-isometric charts (5-axis offset surfaces) need a metric in the march
  and a different `removal`. Not designed here.
- Pinched tips. Where two walls converge, the only strokes that respect the
  engagement bound get shorter than 3 mm, so the tip is left and reported.
  Classic cuts it with short moves. Which is wanted is the owner's call.
- Where a spiral ends, the held roll-out steps radially back by about one
  width of cut. It is in air, but it is a kink.
- With the default minimum clearing width the racetrack entry only serves
  pockets between that width and the smallest round orbit, a band under a
  millimetre wide for a 10 mm tool.
- Patent position: this is in the same public family as FreeCAD's adaptive
  (engagement-controlled stepping). No legal analysis has been done. It does
  not use backfill moves, trochoidal loops inserted at corners, or
  morphed spirals between boundary curves.
