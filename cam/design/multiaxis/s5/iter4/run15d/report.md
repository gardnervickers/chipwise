# S5 run 15d

Run 15d certifies links and entries against the fronts merged at `13536fc7`,
including the 14e leftover regions from `cd44b84b`. The merged control uses
15c link code. All candidate plans use `--fronts harmonic-trial`, the same
parameters, climb direction and one thread. The removable-stock retry
keeps its existing selection rules.

## Posted production results

Arrows read kernel → 15c → 15d. Cycle buckets are seconds from Production
CycleSplit. Non-cutting includes all fed links and rapids, including retracts
and inter-level transfers. The entry counts are the posted replay's counts.

| Sample | Cycle s | Cutting s | Fed links s | Rapid s | Entry s | Non-cutting s | Entries |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket | 1342.30 → 471.60 → 471.60 | 718.47 → 375.82 → 375.82 | 478.32 → 42.86 → 42.86 | 144.29 → 52.92 → 52.92 | 1.21 → 0.00 → 0.00 | 622.62 → 95.79 → 95.79 ✓ | 1 → 0 → 0 |
| Manifold | 2601.60 → 1627.28 → 1404.20 | 1339.35 → 1015.69 → 1031.67 | 748.09 → 108.24 → 125.05 | 96.75 → 87.16 → 93.53 | 417.40 → 416.19 → 153.97 | 844.84 → 195.40 → 218.57 ✓ | 17 → 16 → 16 |
| Mold | 1720.45 → 1519.98 → 1495.84 | 922.71 → 1055.95 → 1128.78 | 424.04 → 112.32 → 131.34 | 118.61 → 97.45 → 102.23 | 255.09 → 254.26 → 133.50 | 542.65 → 209.76 → 233.56 ✓ | 16 → 16 → 16 |

Contact and direction are Production CuttingQuality, reported as mm / moves.
Omissions count exact planner source chords. Every emitted canonical cut also
appeared in decoded NC. Lift counts use the independent in-level view metric.
Reachable residue is the sum of per-level projected areas, which can count the
same XY patch at multiple levels. It is front-coverage context.

| Sample | Lifts | Fed-link contact | Wrong direction | Rapid collisions | Omitted chords | 15d gaps count / mm² | Reachable residue mm² |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket | 424 → 51 → 51 | 0.000 / 0 → 0.000 / 0 → 0.000 / 0 | 0.000 / 0 → 0.000 / 0 → 0.000 / 0 | 0 → 0 → 0 | ref. → 0 → 0 | 0 / 0.000 | 46.20 → 33.42 → 33.42 |
| Manifold | 340 → 219 → 231 | 0.000 / 0 → 0.000 / 0 → 0.000 / 0 | 0.000 / 0 → 0.000 / 0 → 0.000 / 0 | 0 → 0 → 0 | ref. → 26 → 0 | 0 / 0.000 | 954.45 → 6796.27 → 6611.95 |
| Mold | 376 → 202 → 230 | 0.000 / 0 → 0.000 / 0 → 0.000 / 0 | 0.000 / 0 → 0.000 / 0 → 0.000 / 0 | 0 → 0 → 0 | ref. → 5 → 0 | 0 / 0.000 | 350.27 → 1804.11 → 1323.74 |

## Arrivals and the merged-front control

The final certifier tries direct swept clearance, directed climb leads and
staged arrivals. Deferred recovery uses the stock remaining after the other
cuts at the level. It verifies the relief cut and the original chord together
before committing either. The original direction is preserved. If an exact
start remains blocked, a bounded search checks later stations on the chord
and records any skipped prefix with its source pass, length, projected
remaining area and reason. This run needed no recorded gaps.

| Sample | Omitted chords control → 15d | Deferred relief leads | Source chords recovered on deferred replay | Shortened entry groups | Recorded gaps |
| --- | --- | --- | --- | --- | --- |
| Bracket | 0 → 0 | 0 | 0 | 0 | 0 |
| Manifold | 33 → 0 | 14 | 60 | 14 | 0 |
| Mold | 5 → 0 | 5 | 13 | 15 | 0 |

The latest fronts introduced nine Manifold omissions at L5 and removed two
earlier L5 omissions in the merged control. This accounts for the increase
from 26 in 15c to 33 in the control. The L5 final certifier recovered additional
chords that previously reached the deferred pass but were already absent from
the control's final omitted tally.

All eight 15c climb or engagement rejections reproduced on the merged
control at the right racetrack cap, two on each of L0, L2, L3 and L4.
Every witness had 0° left load. The two recurrent committed-stock checks
measured 54.0° and 57.5° against a 50.1303° ceiling, which exceeded it by
3.8697° and 7.3697°. The independent section checks measured 51.0° and
52.5°, respectively. The two witnesses are near (84.6615, 45.0933) and
(84.7196, 45.0751) mm in chart coordinates. [Rejection witnesses](manifold-cap-rejections.csv)

## Entries

The planner replaces the certified air prefix of a native ramp with a transfer
through the cleared column. It uses rapid where the inflated tip clears the
stock and a certified fed descent at tighter landings. A rectangular slot can
drop complete repeated straight turns when the retained deeper turn covers
their swept depth and the landing is clear. Production replay checks the
canonical straight moves for that case. The retained stepdown and original
floor endpoints are replayed on the spike's committed stock.

Manifold's two central lobes still have separate entries at L2, L3, L5, L6
and L7. The plan does not have a certified at-depth connection between them.
Mold L13–L15 retain their long slot ramps because the previous-level column
could not certify a landing on a repeated turn. [Per-level and per-entry timing](entry-timing.md)

## Mold L11

The main roughing batch visits the west bay, northeast corner and southeast
corner in that order. Each right-hand corner receives one roughing visit,
down from two. The number of transfers touching either right-hand corner
roughing group fell from seven to three. Each native pocket is visited once.
Long bay passes preserve their family direction. The continuous perimeter
wall runs through both corner footprints after roughing. Later funnel
leftovers retain the front-supplied stock dependencies. A long transfer to the
first wall and the pocket-access transfers remain visible.

L11 posted cutting was 386.67 → 459.19 s, entry was 50.18 → 12.32 s, and non-cutting was 48.03 → 64.38 s. The front geometry changed between these runs. [Mold L11 machinist view](mold/machinist-level-11.png)

## Planning time

Link-side time includes preparation, routing, ordering, entry work and final
certification, excluding the final cut engagement replay. Total includes
fields, front checks and replay, and discarded trials. The kernel dump
reports an operation total. Wall times use the quiet repeat where available,
with path and tag digests compared to the replayed candidate.

| Sample | Link side s | Total s | Budget s | 15d result |
| --- | --- | --- | --- | --- |
| Bracket | — → 0.124 → 0.087 | 3.277 → 2.427 → 2.386 | 3 | Pass |
| Manifold | — → 0.398 → 0.609 | 4.372 → 2.757 → 3.811 | 3 | Fail |
| Mold | — → 0.617 → 0.558 | 6.943 → 3.101 → 3.531 | 5 | Pass |

Manifold exceeded budget by 0.811 s. The quiet merged-front control
already took 3.682 s with 15c links. In 15d, L5 took 1.816 s, including
1.240 s in front checks and engagement replay. The total outside the
measured link side was 3.203 s. Meeting the full budget needs a reduction
in the fronts-side workload, especially at L5.

The remaining path-quality work spans both sides. The entry side still
needs an at-depth route to consolidate the Manifold lobe entries and a
clear landing to shorten the deepest Mold slots. The Manifold shoulder
and Mold funnel residue remains front-coverage work. Manifold L5 has
1,021.98 mm² of reachable residue against 154.79 mm² in the kernel.
Mold L11 has 452.60 mm² against 170.89 mm² in the kernel. Both levels
replayed every source chord.

## Visual review and receipts

All 37 machinist views were inspected. Bracket retains the notch fan at L0–L2
and perimeter progression at L3–L6. Manifold retains the two lobe starts,
shortening the preceding descents. The L5 leftover paths reach further around
the shoulders and the outer levels keep their perimeter sweeps. Mold L3
and L6 keep parallel exterior returns, L11 groups the corner visits, L12
has several long bay returns, L14–L15 keep their short slot cuts, and L16
has no cut.

- Bracket [L0–L5](bracket/inspected-levels-1.png) · [L6](bracket/inspected-levels-2.png) · [Production replay](bracket/after-camcheck.json) · [Gate log](bracket/posted-replay.log) · [Geometry metrics](bracket/metrics.json) · [Recorded gaps](bracket/recorded-gaps.csv)
- Manifold [L0–L5](manifold/inspected-levels-1.png) · [L6–L11](manifold/inspected-levels-2.png) · [Production replay](manifold/after-camcheck.json) · [Gate log](manifold/posted-replay.log) · [Geometry metrics](manifold/metrics.json) · [Recorded gaps](manifold/recorded-gaps.csv)
- Mold [L0–L5](mold/inspected-levels-1.png) · [L6–L11](mold/inspected-levels-2.png) · [L12–L17](mold/inspected-levels-3.png) · [Production replay](mold/after-camcheck.json) · [Gate log](mold/posted-replay.log) · [Geometry metrics](mold/metrics.json) · [Recorded gaps](mold/recorded-gaps.csv)

## Reproduction

Use the project Nix development shell with
`XDG_CACHE_HOME=/private/tmp/chipwise-s5-nix-cache`, `cargo -j 8 --offline`,
`RAYON_NUM_THREADS=1` and `RUST_TEST_THREADS=1`. Build the release spike via
`cam/spikes/s5-front/Cargo.toml`. From the workspace root, run
`s5 plan target/s5/<sample> cam/spikes/s5-front/out/run15d/<sample> --fronts harmonic-trial`
with `S5_POST_MODEL` set to `cam/spikes/s5-front/out/run13b/<sample>/posted-model.json`. Set
`S5_SAMPLE` and an absolute `S5_AFTER_DIR` for the release
`s5_after_camcheck` test, then run `s5 compare` on the sample. The replay
test used the local cached Quiddity mirror. [Focused tests](focused.log) ·
[Timing, path digests and production summary](summary.json)

