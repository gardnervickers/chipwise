# Contact-limited removal fronts

**The useful part was scheduling independent cuts after a contact-limited march.** Fitting a small set of field controls across each whole pocket produced little additional benefit. A directly extracted radial field failed at the walls. I would keep this as a research result. The clearest remaining opportunity is the geometry of the returns between cuts.

## Matched results

[All 64 rows](matched.csv) use the shared XYZ jerk model for actual chords and the same stock and rates for each method. The margin variant of the march beat Continuous on 9 of 16 levels. Combined XYZ time decreased by 45.0 s (1.42%) despite a 198.0 s improvement in the feed sum. A shorter cut can still be slower when it needs many hard returns. These cases were used during development. They do not estimate performance on independent parts.

| Center domain | Wavefront s | Continuous s | March with margin s | Change vs Continuous | Remaining mm², Continuous → margin |
|---|---:|---:|---:|---:|---:|
| bevel | 134.8 | 149.3 | 144.6 | -3.2% | 1.71 → 0.53 |
| box | 165.4 | 180.4 | 161.0 | -10.8% | 2.79 → 1.34 |
| elbow | 215.4 | 228.0 | 244.0 | +7.0% | 3.75 → 1.18 |
| fillet | 158.7 | 173.4 | 158.5 | -8.6% | 1.92 → 0.12 |
| notch | 240.5 | 259.8 | 263.3 | +1.4% | 3.65 → 1.40 |
| oval | 177.0 | 191.0 | 179.6 | -6.0% | 1.71 → 0.12 |
| round | 109.5 | 114.3 | 112.2 | -1.8% | 1.96 → 0.12 |
| skew | 188.6 | 206.4 | 193.9 | -6.0% | 2.71 → 0.70 |
| slot | 177.4 | 192.8 | 180.5 | -6.4% | 3.06 → 1.19 |
| star | 153.2 | 165.6 | 159.6 | -3.6% | 9.45 → 4.04 |
| tee | 182.7 | 200.3 | 204.7 | +2.2% | 3.58 → 1.47 |
| thin | 101.6 | 105.5 | 106.4 | +0.8% | 2.43 → 1.13 |
| u0 | 265.4 | 269.6 | 282.6 | +4.8% | 3.28 → 0.18 |
| u1 | 253.0 | 262.7 | 265.1 | +0.9% | 3.59 → 0.20 |
| u2 | 307.7 | 349.0 | 344.4 | -1.3% | 3.29 → 0.24 |
| wedge | 110.8 | 119.2 | 121.8 | +2.3% | 8.53 → 2.66 |

| Sum over the development set | Wavefront | Continuous | March with margin |
|---|---:|---:|---:|
| XYZ seconds | 2,941.76 | 3,167.18 | 3,122.21 |
| Feed-only seconds | 2,817.37 | 2,956.48 | 2,758.46 |
| Air in cuts, mm | 2,004 | 2,605 | 312 |
| Link mm | 9,702 | 9,802 | 11,299 |
| Chords | 38,578 | 107,811 | 155,561 |
| Turns over 90° | 385 | 0 | 2,719 |
| Both ends loaded at such turns | 144 | 0 | 0 |
| Lift count | 0 | 15 | 0 |
| Residual mm² | 55.35 | 57.41 | 16.63 |
| Newly left vs Continuous, mm² | 11.27 | 0 | 0.40 |

The margin variant and Continuous had no detected gaps, wrong-side cuts, center departures or link contact at this resolution. Wavefront's faster sum included 20.28 mm of sampled wrong-side engagement and 9.86 mm outside D. The margin variant had p99 at most 45.625° and peak at most 46.875°. Most peaks were 45.625°. The elbow reached 0.97252 mm projected width for 0.9 requested, compared with 0.92547 mm for Continuous. The notch reached 0.93781 mm and accounted for 0.154 mm² of newly left stock. A peak bin count alone can hide disconnected contact. Sampled limits do not certify a continuous bound.

## Question and scope

Can a continuous field encode the order of removal cheaply, and is it useful to optimize that field globally? These are planar development experiments. All generate actual ordered XY chords. None of these Python programs supplies a stock provider, checks a machine program or proves safe motion.

A level has one simple cutter-center polygon D, full pocket stock M, cutter radius R and radial width w. Either winding, repeated vertices and redundant collinear samples are supported. The marcher accepts 0.1 ≤ w/R ≤ 0.6. Its room search must find 0.25R + 0.3625 mm after a 0.001 mm inset. A single 72-chord round entry with orbit min(0.9R, room − 0.3625) is charged separately. It represents the last flat turn of a helix. The calculation starts with no free hole. There is no Z motion, no toolholder geometry and no acceleration model for descent. All cuts are intended to climb. Returns remain at depth.

The generator assumes full stock and uses D to propose the sweeps. [Independent chronological replay](../continuous-eval/README.md) uses the supplied M, prior chords, a leading semicircle and an independent coverage lattice. A partial M, open entry, islands, disconnected domains and change of depth need their own treatment. In particular the driver cannot recognize a D and M pair with an inappropriate full-stock assumption merely by counting rings.

## Three formulations

[Held and Spielberger](https://www.sciencedirect.com/science/article/pii/S0010448509001031) describe smooth width-limited spirals. [Zou et al.](https://arxiv.org/abs/1811.07580) optimize an entire family of levels on a finishing surface. Roughing adds a history-dependent constraint. [Jacso, Matyasi and Szalay](https://link.springer.com/article/10.1007/s00170-019-03834-8) relate engagement angle to immersion and derive non-equidistant offsets. We use the same geometric idea to test candidate directions on the preceding front. The following algorithms and measurements are local experiments.

### A scalar field specified before extraction

[variants.py](variants.py) implements a convex control. For polar coordinates about the pilot, define

    T(ρ, θ) = (ρ − ρ₀ + c R log(ρ/ρ₀)) / (w (a cos² θ + b sin² θ))

Extract T = lap + θ/(2π) along sorted rays including every vertex. Truncate at D, traverse the wall once, split repeated wall intervals and apply the same scheduling rule as the march. The log term follows from the area of an annulus. The cutting edge advances at radius ρ+R while center travel is measured at ρ. Setting dρ/dlap = wρ/(ρ+R) compensates that difference to first order. With c=0 and a=b=1 this is an Archimedean spiral.

The log correction helps a circle. It does not handle wall arrival. At 0.045 mm / 288 bins with c=a=b=1, peak angles for round, box, oval and slot were 45.625°, 101.875°, 98.125° and 119.375°. Changing b to 0.65 gave 60°, 99.375°, 88.75° and 113.125°. The slot still exposed 13.41 mm on the wrong side. Even the round control had a 1.02 mm peak projected width at w=0.9. A second, coarser sweep with a=b=0.55 gave 95° on box and 107.5° on slot. Wall clipping truncates exactly the part of the previous level needed ahead of the cutter. Simple radial spacing cannot certify engagement at that transition.

### Marching the preceding front

[field.py](field.py) carries the field implicitly. Free sections of successive laps give samples of the arrival order. Sections pinned to the wall permit subsequent levels to split. The local geometry comes from a characteristic march. We have no proof that all domains admit a smooth, globally single-valued removal-time function.

For a continuous climb curve let n denote the right normal, u = i n the unit tangent, and α = acos(1−w/R). In complex coordinates the probe at target engagement on a chord of length h lies at

    y = x + n z,     z = R exp(i α) + i h.

Require the probe to touch a disk about a preceding station p. Write q = p − x. The opening root of |n z − q| = R gives

    arg n = arg q − arg z − acos((|q|² + |z|² − R²)/(2 |q| |z|)).

Continue near the previous support index. For compressed long segments include tangency to the translated supporting line when the projected foot lies on the segment. Select the least left turn on this local branch, clip at the first boundary intersection and project onto its directed tangent when blocked. At a reflex corner a backwards normal can leave the angular window. Check the constrained tangent directly against the preceding front. Long repeated wall spans carry an index into that front and can be crossed in one step.

The support index search ranges from two stations back to 39 ahead and can stop four stations past the current best. The nominal step is 0.05R. This is a predictor. A single covered probe does not establish absence of disconnected contact elsewhere on the leading rim. Using 75% of a chord in z improved nominal times, but a 576-bin replay found a 68.44° wedge peak hidden by a coarse screen. The archived driver uses the full step. A resource limit of 800,000 iterations and lost support cause explicit failures. Marching stops after traveling one perimeter without an unpinned run longer than 0.155R. Sharp corners can approach the wall asymptotically. The stop heuristic can leave stock and has no guaranteed global area bound.

Each previously swept wall interval separates active cuts. A directed edge preserves chronology between cuts whose axis-aligned bounds overlap after expansion by R and rounding allowance. Disjoint swept capsules commute for this planar subtraction model. Choose the nearest ready start, using visible previously visited reflex vertices if a straight chord would leave D. This reduces travel but does not prove link clearance. At fixed cutting geometry the serial order vs reordered XYZ times in seconds were 184.70 vs 160.78 on box, 223.01 vs 179.62 on oval, 254.66 vs 180.28 on slot and 163.08 vs 158.28 on fillet. All four passed the basic replay link screens. This ablation used the unmodified marcher with and without `--serial`.

Four-decimal relinking on a nominally straight slanted wall can protrude beyond the chord chain it replaces. The unmodified driver exposed 13.4–37.0 mm of links at 0.625° peak on bevel, skew, star and wedge. Lattice contact ranged from 0 to 0.0016 mm². Full-precision emission removed this effect on all four at 576 bins / 0.025 mm / 0.04 mm pitch. The `--margin` variant instead jogs 0.01 mm inward over at most 0.4 mm at each end of same-wall returns longer than 0.01 mm before rounding. Its geometry also passed this finer check on all four, thin and U1. This remains a candidate requiring verification. It provides no guaranteed radial link clearance at the endpoints.

### Fitting the shape across the whole pocket

[search.py](search.py) asks whether it pays to delay one region so later fronts arrive in a better order. It applies [a small change](speed.patch) to a scratch copy of the frozen marcher. Let ξ and η be coordinates relative to its initial seed, projected onto the principal directions of the boundary vertices and divided by their maximum absolute extents. In the contact equation replace w with w(1−A f). The six modes use ξ², η², positive and negative half-axis ξ², and (ξ±η)²/4. A is 0.035, 0.14 or 0.35. Delays allow timing changes without increasing the local requested width. A basis coefficient affects many laps and future wall arrivals. It is a restricted control family.

First evaluate the original seed, the two shifts of ±0.5 times the available principal extent after subtracting R, and four quarter-turn phases at each position. Test all 18 nonzero fields at the original seed and at the best admissible alternate seed. Rank the complete geometry in each group by the shared XYZ clock. Replay in increasing time order until one qualifies. Require zero sampled link exposure, link-stock cells, wrong side, gaps and sampled center departures. At w/R=0.3 use p99 ≤46.25°, peak ≤46.875°, projected width ≤1.08w, ≤0.1 mm² additional total residue and ≤0.5 mm² newly left relative to the unshifted margin run. These tolerances are for ranking research proposals only.

| Pocket | Unshifted | Other seed | Best nonzero delay |
|---|---:|---:|---:|
| Box | 161.00 | 161.00 | 162.09 |
| Wedge | 121.84 | 131.33 | 122.79 |
| Slot | 180.47 | 180.47 | 180.92 |
| Oval | 179.62 | 179.11 | 179.99 |
| Elbow | 243.97 rejected | 242.41 | 242.75 |
| Round | 112.21 | 112.21 | 112.03 |
| Thin | 106.37 | 106.37 | 106.49 |

Of 336 proposals, four had an outside seed. All other proposals went through timing. [Replay results](fit.csv) record the 29 that needed a stock check. The unshifted elbow failed at 0.97252 mm against 0.972 mm. One altered wedge seed reached 2.11 mm. Only the circle improved on both simpler controls, by 0.18 s. Search took about 4–12 s per small pocket on this host. The gains do not justify that cost here. This leaves open more expressive shapes and objectives. In particular, a family that can change the topology of the initial cut could change the return-length floor of a narrow passage.

## Cost and limits

[Scaling runs](scaling.csv) report Python extraction medians in ms, one warmup then three runs per case. Replacing a 100-edge circle with an 800-edge approximation took 26.8 → 45.5 ms for marching and 17.9 → 224.8 ms for direct polar extraction. The corresponding ellipse took 30.8 → 125.2 ms and 23.0 → 243.1 ms. The polar prototype scans every edge on every ray, includes all vertex rays and iterates all the way to the outermost lap. Its worst cost includes O(V² + VL) for V edges and L laps even with a fixed number of uniform angular samples. A sorted convex ray walk could remove that quadratic intersection cost. It would not resolve wall contact.

For N generated stations the march probes at most 42 prior segments per step. Other work depends on occupancy of the local wall grid, pinned intervals per wall and V. The pilot search can take O(V²) on narrow domains. The wall grid uses O(V + perimeter/R) postings. Long straight pinned returns jump to the end of the recorded span but repeated traversals of densely faceted curves can still be expensive. On a 10 mm wide center strip, increasing its length from 40 to 320 mm increased the output from 5,566 to 43,961 chords and the time from 21.5 to 176.4 ms. The three curved U examples took about 0.6–0.9 s per proposal. They repeatedly traverse the bend facets and require more visibility checks.

For K separated cuts, scheduling checks O(K²) pairs and can store that many dependencies. Convex scheduling avoids reflex routing. With B visited reflex vertices, the visibility check costs O(V) per proposed chord and a blocked link can require O(B² V) work. These and the repeated curved-wall traversals are important limits. Storage also includes all generated stations, the pilot and emitted chords. The scaling CSV's last column is cumulative process high-water RSS, in bytes on this Mac. It is not per-level allocation.

Rotation, reversed winding and collinear subdivision checks are in [test_field.py](test_field.py). Motion ties, sampling phase, curve tessellation, orientation of the first edge, floating-point differences and coordinate rounding can affect the result. A new domain can fail to supply a local support, lose a component at a pin, exceed the iteration limit, or require a return outside the modeled free space. Visibility does not replace stock replay. There is no fallback to an existing planner. Any production implementation would need to propose geometry against StockView and retain the shared link, entry, verification and release checks.

## Reproduce

From the repository root in the project shell, Python 3.10+ and patch are needed. The measured Mac used Python 3.14.10, the local quick driver with SHA-256 `3fb1f52dd1eae821c186c3d0b08aac370d1d77f3208fd75a7a9e36ec6f1ff61c`, and the shared [timing](../roughing-comparison/timing.rs) and [replay](../continuous-eval/replay.rs) sources. Local HEAD was 3b4ebca22 with other work in progress. The recorded driver was a preexisting binary. A rebuild can differ.

```sh
d=docs/research/removal-field
e=docs/research/continuous-eval
out=$(mktemp -d)
python3 docs/research/roughing-comparison/build.py "$out"
python3 "$d/test_field.py"
python3 "$d/coupons.py" "$out/cases"
python3 "$e/evaluate.py" --make-coupons "$out/synthetic"
cp "$out"/synthetic/u*.txt "$out/cases/"
python3 "$d/measure.py" --tools "$out" --archive "$out/json" \
    "$out"/cases/*.txt > "$out/matched.csv"
python3 "$d/scaling.py" > "$out/scaling.csv"
python3 "$d/search.py" --tools "$out" --table \
    "$out"/cases/{box,wedge,slot,oval,elbow,round,thin}.txt > "$out/search.csv"
```

The main comparison uses [the shared settings](../roughing-comparison/score.py) for the adaptive drivers, 600 mm/min for cuts and entry, 1,200 for links, 18,000 for lifted XY, 0.045 mm longitudinal replay steps, 0.04 mm coverage pitch and 288 bins. The fixed 0.3625 mm entry margin of the Python variants matches the shared nominal R=3 case. It differs by about 0.104 mm from the configured control clearance at each of R=2 and R=4. The experiments do not compare vertical time. `driver_wall_ms` measures local proposal generation including rounding, plus process startup and parsing for the external Rust driver. It is unsuitable for comparing implementations.

For single cases substitute any supported level as `$level`. The default search command requires nonzero spatial control. `--group best` admits the other two groups and reports which one won. The batch table includes all controls. [fit.csv](fit.csv) keeps only those with chronological replay results.

```sh
level="$out/cases/box.txt"
python3 "$d/field.py" "$level" > "$out/field.json"
python3 "$d/variants.py" --margin "$level" > "$out/margin.json"
python3 "$d/search.py" --tools "$out" "$level" > "$out/fit.json"
python3 "$e/evaluate.py" --replay "$out/replay" \
    --sample-step .045 --coverage-step .04 --angles 288 \
    --driver "serial=python3 $d/field.py --serial {level}" \
    --driver "field=python3 $d/field.py {level}" \
    --driver "margin=python3 $d/variants.py --margin {level}" \
    --driver "polar=python3 $d/variants.py --margin --polar 1 1 1 {level}" \
    --driver "anisotropic=python3 $d/variants.py --margin --polar 1 .65 1 {level}" \
    --archive "$out/controls" "$out"/cases/{box,oval,round,slot}.txt > "$out/controls.csv"
"$out/timing" "$out"/controls/*.json
```
