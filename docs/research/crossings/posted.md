# What drives long returns and rough-wall stock?

Experiments starting at `dd90f7b7c` isolate [cut order](https://github.com/gardnervickers/chipwise/issues/606),
[wall coverage](https://github.com/gardnervickers/chipwise/issues/607)
and [circular entry](https://github.com/gardnervickers/chipwise/issues/608).
The bracket and manifold used exact-path LinuxCNC output, a Ø6 flat tool, climb cutting,
0.2 mm allowances, 0.9 mm width, F1200 cutting and F300 entry.
All times are software estimates. The jobs omit workholding.

## Can earlier front selection save the return trip?

Keep the existing order. One long bracket return joins the two ends of
successive C-shaped cuts around a shoulder. Reversing the next cut would
change the cutting direction. Staying low over the part would cross Z25
at Z22.55. Forcing that 88.06 mm shortcut after line 641 in a truncated
replay produced one collision and 2.375 mm of gouge. The original lifts
to Z35.0001.

An experimental search let the approach cost through the first loaded
chord influence the next start. Near the end of an open guide, it could
take a useful suffix of another guide. Each trial saw the same incoming
stock. Only the winner changed stock for the following cuts. That shortened
the transfers but broke up productive cuts, leaving more distance to feed.

| Job and order | Horizontal rapids | Horizontal mm | Fed mm | Replay s | Remaining mm³ | Kernel planning s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket, original | 216 | 14,067 | 32,512 | 2,130.55 | 209,952.26 | 6.32–6.34 |
| Bracket, alternate starts | 80 | 5,189 | 35,951 | 2,072.97 | 209,952.44 | 18.25–18.29 |
| Manifold, original | 37 | 2,786 | 24,509 | 1,378.11 | 268,441.28 | 4.03 |
| Manifold, alternate starts | 37 | 2,407 | 25,419 | 1,417.22 | 268,441.38 | 6.48–6.50 |

Replay uses the issue's 3,000 mm/min rapid setting and 0.25 mm grid.
Planning times are two paired runs in alternating order on a Mac with
two Rayon workers. The generic machine actually allows 8,000 mm/min.
At that rate, summing decoded segment lengths at programmed rates puts
the bracket at 1,916.88 s originally and 1,997.27 s with alternate starts.
Segment count rises from 53,643 to 90,225. Pricing two complete levels
before committing a change rejected the alternative on both parts and
reproduced the original programs byte for byte.

All four complete programs had zero detected stock collisions and gouge.
The bracket pair differed by 0.19 mm³ at 0.15 mm replay spacing. A separate
chronological heightfield at 0.0625 mm pitch, sampling every 0.08 mm or
less along level cutting feeds, measured about 47° peak contact on all four.
Similar volumes and sampled peaks alone cannot establish equivalent coverage.

### How much could reordering whole cuts save?

[posted.py](posted.py) holds the outside entry and exit fixed and splits
only at vertical lifts, a horizontal rapid and vertical descents between
level runs. A ramp, a curve or a change of cutting or clearance height ends
a group. A helix with identical XY endpoints must never count as a lift.
Each chain retains its internal feeds and direction. The computation
preserves the order of chains within a cutter diameter plus 0.0002 mm of
each other, even if they only overlap in air. Dynamic programming minimizes
horizontal distance over the remaining orders. Possible new approaches
still need clearance checks. This diagnostic never rewrites motion.

| Original | Groups | Chains | Horizontal mm in groups | Best saving mm | Optimistic ceiling mm |
| --- | ---: | ---: | ---: | ---: | ---: |
| Bracket | 11 | 173 | 12,412.04 | 0 | 141.34 |
| Manifold | 2 | 19 | 1,978.39 | 0 | 1.23 |

The ceiling even permits disconnected cycles and ignores dependencies.
It amounts to 2.83 s on the bracket at the comparison speed. The groups
cover 88% and 71% of horizontal travel respectively. The result leaves
changing the shape of the cutting runs and the excluded travel open.

Run the following from the repository root at the stated revision with
the two job files and diagnostic copied from this directory. Use the
[same Python dependencies as the planar study](README.md#reproduction).
The experimental start search was discarded. These commands repeat
the ordering bound on the planner in the checkout.

```sh
nix develop -c cargo build --locked --profile quick -p chipwise-cam-server -p chipwise-gcode-cli
x=docs/research/crossings
t=$(mktemp -d)
python "$x/test_crossings.py"
for part in bracket manifold; do
    job=bracket-roughing
    height=35
    if [ "$part" = manifold ]; then job=manifold; height=50; fi
    printf '{"initial_machine_xyz":[0,0,%s],"rapid_rate_mm_min":3000}\n' "$height" > "$t/machine.json"
    target/quick/chipwise-cam post "cam/samples/$part.step" --job "$x/$job.job.json" --out "$t/$part.ngc"
    target/quick/chipwise-gcode interpret "$t/$part.ngc" --machine "$t/machine.json" --json > "$t/$part.json"
    python "$x/posted.py" "$t/$part.json" 6
done
```

## How much wall stock comes from the protected boundary?

The Ø20 pocket allows a 6.8 mm centre radius. The original protected
domain ended at 6.767 mm before the adaptive planner applied its own
wall margin. A tighter bound on the placed STEP surface lets the planar
section use a smaller error reserve. This leaves the allowance, projected
union error, offset tolerance, adaptive margin and engagement checks intact.
The bracket mesh qualified at about 0.00371 mm error. A missing or
unqualified source uses the original projection. The table isolates the
projection change, including cancellation of opposing snapped edges
before the planar union. Entry helices still use the original chords.

| Job | Extra rough-floor area mm² | Level peak | Opening peak | Replay s |
| --- | ---: | ---: | ---: | ---: |
| Ø20, 3 mm stepdown | 4.64 → 1.50 | 47° → 46° | 46° → 44° | 52.16 → 51.50 |
| Ø20, 2 mm stepdown | 4.64 → 1.50 | 47° → 46° | 46° → 44° | 68.51 → 68.30 |
| Ø15 counterbore, 3 mm | 3.35 → 1.05 | 46° → 46° | 44° → 44° | 49.92 → 50.24 |

Use the two jobs in #607 and change only the stepdown for the second
row. Measure inside the requested rough boundary 0.02 mm above the rough
floor on a 0.0125 mm grid. Opening means the first 6 mm of level feed
per depth, excluding the ramp. Peak measurements use the same heightfield
as above. These estimates cannot resolve a one-degree difference reliably.
On the first refinement, before cancelling internal edges, cold
operation planning cost an additional 87–223 ms on the Mac.

A separate section integration at 0.003125 mm spacing measured 1.50 and
1.06 mm² after the change. On a Ø40 pocket with an eccentric protected
island, a Ø5 tool and 0.35 mm allowance, extra area fell from 10.44 to
3.21 mm². The decoded cutter stayed at least 0.017 mm outside the
protected island and wall. On the complete parts the projection alone
removed about 127 mm³ more on the bracket and 69 mm³ more on the manifold
at 0.25 mm replay pitch. Those paths differ from the order experiment.

### Where sampling matters

On the first refinement, intersecting the leading rim with earlier
posted sweeps exposed a narrow crescent on the complete bracket. At
Z20.1 two adjacent chords read 0.885 and 0.871 mm on the planner's
R/128 stock grid.
The continuous footprints reached 1.084 and 1.101 mm against a 0.90 mm
setting. A half-cell shift caught both. The original bracket and manifold
also exhibited this effect. A denser grid can still miss thin crescents.
The [width check](../../../crates/chipwise-adaptive/DESIGN.md#cutting-and-returning)
applies to the sampled stock. A continuous limit would require checking
the portion of a sweep beyond the requested width against remaining stock,
including after joins.

## What changes when the entry stays circular?

The [opening rule](../../../crates/chipwise-adaptive/DESIGN.md) reserves
space for the arc between chord endpoints. It also limits the stock that
later cuts can assume is gone. This can move an approach or a subsequent
cut. Replacing lines with arcs in an existing program misses both effects.

Count descending feeds with XY motion in the decoded program. The middle
column of counts isolates the new wall projection. The final replay
includes both changes and uses the same 3,000 mm/min comparison rapid.

| Job | Original G1 | Projection alone G1 | Combined G3 | Floor laps | Replay s, original → combined |
| --- | ---: | ---: | ---: | ---: | ---: |
| Bracket | 6,822 | 6,652 | 193 | 17 | 2,130.55 → 2,157.12 |
| Manifold | 1,864 | 1,864 | 56 | 8 | 1,378.11 → 1,400.25 |
| Ø20, 3 mm stepdown | 360 | 360 | 10 | 2 | 52.16 → 51.75 |
| Ø20, 2 mm stepdown | 363 | 363 | 12 | 3 | 68.51 → 68.33 |
| Ø15, 3 mm stepdown | 483 | 483 | 15 | 3 | 49.92 → 50.41 |

On these programs each descent ended at the same posted point as its
projection-only counterpart and closed a full lap at F300. The steepest
decoded descent was 2.984° for a 3° limit and 3.979° for a 4° limit.
For an arc, divide the axial drop by the absolute sweep in radians times
the smaller endpoint radius to bound the slope. Read the interpreted
segments since a block may start with a plane selection such as `G17 G3`.

The Ø20 and Ø15 sections now leave 1.48 and 1.06 mm² respectively at
0.003125 mm spacing. The combined complete jobs showed no gouge or
collision at 0.25 mm replay spacing. Shorter programs did not consistently
reduce modeled time. The ordering calculation still found zero savings
across 173 bracket chains and 24 manifold chains with fixed dependencies.

The [tilted pocket test](../../../crates/chipwise/tests/tilted_pocket.rs)
cuts the same pocket at 28°. The locked table post can express the entry
in its carriage plane. The TCP post must linearize it in the oblique work
frame. Both cases check the floor, the first cut's stock and the repeated
operation.
