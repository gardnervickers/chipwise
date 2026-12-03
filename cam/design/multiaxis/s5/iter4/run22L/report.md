# S5 run 22L — level tracking

The offline experiment reached the sample replays because all 16 a and b cases matched the reference coverage and left zero slivers. The identity proof failed on pass geometry and pass count. The figure and measurement files describe the opt-in planner selected by `S5_LEVEL_TRACK=1`.

## Identity findings

The reference is the archived default planner at `401b85c8`. Each coupon uses the frozen base, rotate, shift, mirror, double, wall-plus, wall-minus and dump inputs. The identity comparison pairs tagged passes by sequence and family and checks the body in both directions within the operation tolerance, or 0.010 mm when the operation supplies none. It excludes one tool radius of travel at each end. Tagged passes also preserve consecutive laps in a spiral, which can form a single removing range in replay. [Identity gates](identity-gates.csv) · [Twin gates](twin-gates.csv)

The first a level was 0.24087 against the reference's 0.22896. Both started from the stock edge and cut across the same band, but at world x = 25 mm their centre lines differed by 0.080 mm on the first pass. The candidate ran three tracked passes and one wall offset. A short air gap split one tracked pass into two tags, leaving five tags against four.

Base b ran six closed laps with five uninterrupted level blends and one certificate attempt per emitted tracked chord. Its first level was 0.06770 against 0.06387 in the reference. The wider later levels reached the wall strip after six laps. The wall offset covered the stock the reference reached using two additional open passes. Mirror and double took five laps before a section load refusal interrupted the next lap. Their subsequent open passes changed the family histogram.

On n and l, load and direction refusals cut pass bodies short. The succeeding departures and starts increased pass counts while the remaining wall strips and bite handoffs recovered coverage. All 32 coupon variants matched coverage, slivers, cleanup and wall skin. The pass-count and interior-path tests failed across that matrix. Mirror failed the twin check on b, l and n. Double also failed on b and n.

The clearance-face prediction can miss peak load between sample stations or on scheduled stock above the section plane. Scheduled load was the most frequent tracked interruption on Bracket L3 and Mold L11. Mold recorded 111 such interruptions and 13 accepted local reductions. Verified tangent departures or retraces handled most ends. The tracker recorded one lift at Bracket L3 and eight at Mold L11 when those departures failed.

## Sample findings

The first Mold replay omitted 280 wall cutting chords because the posted scheduler could not certify their arrivals. Enabling the existing scheduled wall check on the initial plan removed those omissions. All three final sample prefixes reported zero omitted exported cuts or entries and zero whole-level retries in the planner. The independent posted checks recorded zero target-level omissions, rapid collisions, wrong-direction contact and engaged fed links. The whole-operation camcheck exited 101 after writing each receipt. The Bracket assertions flagged the empty suffix. Mold also lacked horizontal floor cuts at L4, L5, L7, L8 and L10 and had no posted cutting or entries at L6.

Bracket L3 dropped from 100% coverage in the pilot to 98.358% with the first-plan wall check. The final replay left 24.548 mm², 23 slivers and five cleanup passes. Bracket L5 left the entire 681.328 mm² target. Its exterior approach reached the scheduled load ceiling and the bite fallback found no reachable station with a certified removing step. Mold L11 reached 87.423% coverage against 92.780% in the reference. It left 86 slivers and 190.63 mm of reachable wall over tolerance.

## Evaluator gates

| Case | Matching coverage | Zero slivers | Matching cleanup | Wall skin in tolerance | Tagged count within 10% | Bodies in tolerance | Passing twins |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| a | 8/8 | 8/8 | 8/8 | 8/8 | 0/8 | 0/8 | 4/4 |
| b | 8/8 | 8/8 | 8/8 | 8/8 | 0/8 | 0/8 | 2/4 |
| l | 8/8 | 8/8 | 8/8 | 8/8 | 0/8 | 0/8 | 3/4 |
| n | 8/8 | 8/8 | 8/8 | 8/8 | 0/8 | 0/8 | 2/4 |
| Bracket L3 | 0/1 | 0/1 | 0/1 | 0/1 | 0/1 | 0/1 | — |
| Bracket L5 | 0/1 | 1/1 | 1/1 | 0/1 | 0/1 | 0/1 | — |
| Mold L11 | 0/1 | 0/1 | 0/1 | 0/1 | 0/1 | 0/1 | — |

Base-case coverage and stock measurements follow. The detailed ledger includes the full wall percentile and reachability results for each variant and method.

| Case | Method | Coverage % | Sliver count / area mm² | Cleanup passes | Wall over tolerance mm | Tagged passes | Tracked certificates / chord | Buried starts to bites |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| a | Current | 100.000 | 0 / 0.000 | 0 | 0.00 | 4 | — | — |
| a | Tracker | 100.000 | 0 / 0.000 | 0 | 0.00 | 5 | 1.000 | 0 |
| b | Current | 100.000 | 0 / 0.000 | 0 | 0.00 | 9 | — | — |
| b | Tracker | 100.000 | 0 / 0.000 | 0 | 0.00 | 7 | 1.000 | 0 |
| l | Current | 100.000 | 0 / 0.000 | 0 | 0.00 | 4 | — | — |
| l | Tracker | 100.000 | 0 / 0.000 | 0 | 0.00 | 19 | 1.025 | 0 |
| n | Current | 100.000 | 0 / 0.000 | 0 | 0.00 | 12 | — | — |
| n | Tracker | 100.000 | 0 / 0.000 | 0 | 0.00 | 26 | 1.020 | 0 |
| Bracket L3 | Current | 100.000 | 0 / 0.000 | 0 | 0.00 | 13 | — | — |
| Bracket L3 | Tracker | 98.358 | 23 / 24.548 | 5 | 95.23 | 29 | 1.016 | 1 |
| Bracket L5 | Current | 100.000 | 0 / 0.000 | 0 | 0.00 | 12 | — | — |
| Bracket L5 | Tracker | 0.000 | 0 / 0.000 | 0 | 80.00 | 1 | 1.571 | 0 |
| Mold L11 | Current | 92.780 | 81 / 61.286 | 7 | 149.27 | 126 | — | — |
| Mold L11 | Tracker | 87.423 | 86 / 58.518 | 12 | 190.63 | 213 | 1.054 | 22 |

## Timing

| Base case | Method | Plan s | Exact-stop cut / noncut s | Blended cut / noncut s |
| --- | --- | ---: | ---: | ---: |
| a | Kernel | 0.011 | 1.79 / 0.80 | 0.73 / 0.50 |
| a | Current | 1.070 | 16.17 / 4.92 | 5.46 / 2.03 |
| a | Tracker | 0.105 | 13.86 / 3.44 | 5.54 / 2.15 |
| b | Kernel | 0.097 | 63.32 / 45.41 | 28.61 / 22.57 |
| b | Current | 3.430 | 108.92 / 1.23 | 29.06 / 0.80 |
| b | Tracker | 0.484 | 102.18 / 0.31 | 27.77 / 0.17 |
| l | Kernel | 0.117 | 34.74 / 52.53 | 15.82 / 25.70 |
| l | Current | 1.037 | 34.14 / 1.72 | 8.54 / 1.18 |
| l | Tracker | 0.757 | 46.43 / 11.20 | 10.60 / 4.93 |
| n | Kernel | 0.705 | 105.01 / 354.12 | 40.54 / 158.60 |
| n | Current | 3.010 | 114.13 / 12.89 | 35.59 / 8.24 |
| n | Tracker | 0.968 | 132.96 / 21.50 | 41.88 / 12.51 |
| Bracket L3 | Kernel | 0.594 | 74.63 / 92.83 | 33.93 / 83.03 |
| Bracket L3 | Current | 2.859 | 78.24 / 16.50 | 32.41 / 15.95 |
| Bracket L3 | Tracker | 1.212 | 68.13 / 23.69 | 23.30 / 22.15 |
| Bracket L5 | Kernel | 0.602 | 78.56 / 81.17 | 31.31 / 71.81 |
| Bracket L5 | Current | 9.680 | 79.55 / 15.29 | 32.83 / 15.17 |
| Bracket L5 | Tracker | 0.168 | 0.12 / 1.79 | 0.10 / 0.38 |
| Mold L11 | Kernel | 1.074 | 225.28 / 143.60 | 87.59 / 130.61 |
| Mold L11 | Current | 51.043 | 385.61 / 69.71 | 102.42 / 68.73 |
| Mold L11 | Tracker | 36.461 | 411.31 / 121.87 | 132.83 / 128.08 |

## Posted replay

| Case | Omitted cutting chords | Omitted entry chords | Rapid collisions | Wrong-direction contact mm | Engaged fed links mm |
| --- | ---: | ---: | ---: | ---: | ---: |
| Bracket L3 | 0 | 0 | 0 | 0.000 | 0.000 |
| Bracket L5 | 0 | 0 | 0 | 0.000 | 0.000 |
| Mold L11 | 0 | 0 | 0 | 0.000 | 0.000 |

## Planner and measurements

The candidate reuses the Poisson predictor and corrects its target from local engagement probes at most twice. It advances along the level tangent and projects to the level in the intrinsic chart. The existing slide and chord certificate handle boundaries and stock. Every accepted local reduction appears in the planner receipt. The march retains the accepted prefix at a refusal and uses a certified tangent exit or exact retrace when one can be reached. The original bite stepper takes over when an exterior start or a productive tracked prefix is unavailable. The existing thin-strip wall rule runs during clearing and uses its scheduled-stock check on the first plan when posted stock is available.

Timings are the minimum of three target-level plan times at four configured Rayon workers. The coupon exact-stop figures use the synthetic block replay. Bracket and Mold use the production posted exact-stop cut and noncut buckets at the target level after replaying the chronological prefix. The whole-operation camcheck also sees the empty suffix used for prefix isolation, so use the target-level contact, collision and omission fields for these cases. Blended seconds come from the independent replay in both cases. The certificate ratio counts tracked body and departure certificate attempts, including refusals, over emitted tracked cutting chords. The CSV also includes bite counts, transient sliver checkpoints, wall p50/p95/max, and unreachable wall length. The coverage-and-sliver column applies to every measurement. Only the a and b rows determine the early stop. [Metrics](metrics.csv) · [Pass checkpoints](passes.csv) · [Planner receipts](planner-receipts.json)

Flag-off a/base and b/base matched the archived reference exactly for motion coordinates and kinds, pass and lead tags, gaps, path exceptions and finishing stretches. The four flag-on coupon bases also matched their earlier receipts after the posted wall check changed. The focused wavefront tests passed 10 and the evaluator tests passed 27, with one existing ignored test in each filter.

The reported experiment uses a frozen release binary for each timed set. The initial closest-air pilot produced 97 tags on a/base and seven on b/base. Adding entry incidence restored the three main a bands, but using that rank on closed contours fragmented b. Applying it only where the level meets the legal boundary restored b/base's six laps. The pilot measurements retain both timing models and the corresponding residue, cleanup and wall gates. [Pilot metrics](pilot-metrics.csv)

## Reproduction

From the front worktree, enter the existing Chipwise shell and build the standalone binary offline.

```sh
CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 nix develop ~/src/github.com/gardnervickers/chipwise -c \
  cargo build --release --offline -j 8 --manifest-path cam/spikes/s5-front/Cargo.toml
```

Copy the release binary to the scratch directory and select it with `--binary`. The driver reads the input and reference receipts from run 22s2. Pass `--reference` if that archive has moved. [Measurement driver](measure.py) · [Run 22s2](../run22s2/report.md)

```sh
python3 cam/design/multiaxis/s5/iter4/run22L/measure.py measure --stage identity --binary /tmp/s5-run22L/trial/s5
python3 cam/design/multiaxis/s5/iter4/run22L/measure.py measure --stage remaining --binary /tmp/s5-run22L/trial/s5
python3 cam/design/multiaxis/s5/iter4/run22L/measure.py report --stage all --output cam/design/multiaxis/s5/iter4/run22L
```

Machinist views for the measured paths. [b](b.png) · [Bracket L3](bracket-l3.png) · [Mold L11](mold-l11.png)
