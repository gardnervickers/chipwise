# S5 run 15c

The frozen control is d8d03cfb with 15b links and the merged trimmed fronts.
Both the control and 15c use `--fronts harmonic-trial` for all samples. This
preserves the incomplete trimmed fronts that the regular harmonic mode can
roll back. The stock model and the planner configuration are common across
runs, and both the planner and production replay use one thread.

The source changes are in `main.rs`, `plan/motion.rs`, `plan/order.rs`,
`plan/order/family.rs`, `plan/stock_route.rs`, `plan/entry/clearance.rs`,
`plan/entry/staged_arrival.rs` and the production `section_dump.rs` test.
The second planning run reproduced all 37 paths and their tags.
[Repeat hashes](determinism.json)

## Production results

Each arrow reads kernel → 15b (historical fronts) → 15c (trimmed fronts).
CycleSplit and CuttingQuality come from the production LinuxCNC NC replay.
Non-cutting is posted fed-link plus rapid time. Retracts and transfers already
appear in one of those buckets. Lift counts use the same independent in-level
definition as the 15b report. Link classes T/F/R/L are tangent continuation or
lead, floor feed, floor rapid and elevated transfer. Classes include access
and exit and coalesce adjacent equivalent certificate spans. The kernel
dump has no tangent tags. All omitted counts refer to exact source cut chords.

| Sample | Cycle s | Cutting s | Fed links s | Rapid s | Entry s | Non-cutting s | Lifts | T/F/R/L | Fed contact mm / moves | Wrong direction mm / moves | Rapid collisions | Omitted chords | Link plan s | Total plan s | Budget s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket | 1342.30 → 472.29 → 471.60 | 718.47 → 375.62 → 375.82 | 478.32 → 39.71 → 42.86 | 144.29 → 56.96 → 52.92 | 1.21 → 0.00 → 0.00 | 622.62 → 96.67 → 95.79 | 424 → 17 → 51 | —/2169/0/431 → 180/46/92/25 → 182/21/38/59 | 0.000 / 0 → 0.000 / 0 → 0.000 / 0 | 0.000 / 0 → 0.000 / 0 → 0.000 / 0 | 0 → 0 → 0 | ref. → 2 → 0 | — → 0.472 → 0.124 | 3.277 → 6.736 → 2.427 | 3 |
| Manifold | 2601.60 → 2140.16 → 1627.28 | 1339.35 → 1387.09 → 1015.69 | 748.09 → 233.09 → 108.24 | 96.75 → 103.80 → 87.16 | 417.40 → 416.19 → 416.19 | 844.84 → 336.88 → 195.40 | 340 → 320 → 219 | —/5514/0/352 → 14/595/37/333 → 298/160/14/232 | 0.000 / 0 → 0.000 / 0 → 0.000 / 0 | 0.000 / 0 → 0.000 / 0 → 0.000 / 0 | 0 → 0 → 0 | ref. → 12 → 26 | — → 0.804 → 0.398 | 4.372 → 19.888 → 2.757 | 3 |
| Mold | 1720.45 → 2789.33 → 1519.98 | 922.71 → 2160.20 → 1055.95 | 424.04 → 260.67 → 112.32 | 118.61 → 114.19 → 97.45 | 255.09 → 254.26 → 254.26 | 542.65 → 374.86 → 209.76 | 376 → 235 → 202 | —/2490/0/393 → 41/252/145/253 → 123/66/11/220 | 0.000 / 0 → 0.000 / 0 → 0.000 / 0 | 0.000 / 0 → 0.000 / 0 → 0.000 / 0 | 0 → 0 → 0 | ref. → 1 → 5 | — → 2.541 → 0.617 | 6.943 → 13.682 → 3.101 | 5 |

## Same-front control

| Sample | Posted non-cutting s | Cutting s | Lifts | Omitted chords | Link-side plan s | Total plan s |
| --- | --- | --- | --- | --- | --- | --- |
| Bracket | 96.80 → 95.79 | 375.82 → 375.82 | 17 → 51 | 0 → 0 | 0.480 → 0.124 | 8.105 → 2.427 |
| Manifold | 190.04 → 195.40 | 1015.69 → 1015.69 | 158 → 219 | 26 → 26 | 0.588 → 0.398 | 2.616 → 2.757 |
| Mold | 207.53 → 209.76 | 1055.95 → 1055.95 | 155 → 202 | 5 → 5 | 3.871 → 0.617 | 5.972 → 3.101 |

## Mold L11 family order

Closed or connected source runs, native entries and overlapping swept
bounds constrain the order. Between those boundaries the solver schedules
whole directed families with fixed front order inside each family. It
makes cleanup jobs eligible after front jobs and wall jobs eligible last.
It uses Held–Karp for groups of up to 12 and deterministic greedy plus
directed 2-opt above that. For consecutive long passes with matching entry
and exit banks, the candidate return stays within one cutter radius of
the direct return corridor. The final certifier checks the chosen motions
chronologically at the actual swept stock depth. Split front spans and
stock-dependent groups retain their required source order.

At L11 the solver reordered 24 pass spans in
1 independent batch. The long bay passes
start at the south bank and cut north. 13 of 21 neighboring long
passes were consecutive in the merged control. 17 of 21 are
consecutive in 15c. Short and stock-dependent spans still interrupt the
family, and diagonal transfers to the right-side features remain. L11
posted non-cutting time was 141.28 s in historical 15b, 45.97 s on the
same-front control, and 48.03 s in 15c. Posted cutting was 386.665 s in
both same-front runs.

[14a reference](../../../../design/multiaxis/s5/iter4/run14a/mold/machinist-level-11.png) · [Merged control](mold/machinist-level-11-control.png) · [15c machinist view](mold/machinist-level-11.png)

## Mold L12 cutting change

14b emitted the widened-mask retry at L12. It posted 587.735 s of cutting
and omitted eight chords. An intermediate 15b link build retained that
mask, restored all eight chords, and posted 588.185 s. Better arrival
recovery in the next build let the original-mask plan through, so the
existing retry no longer ran. That plan posted 843.941 s and removed
687.375 mm² more sampled material.

The 256.206 s increase comprises 0.449 s in the same-mask recovery and
255.756 s when the selected plan changed. Of the latter, 246.749 s is
source front geometry and 9.007 s is net added arrival cutting. The staged
arrival accounts for 0.375 s across two cutting blocks in final 15b.
The L12 variants that changed only the feed or rapid link commands posted
the same cutting time. The receipt apportions each merged NC block by
recomputing its exact-stop duration with and without the added arrival
geometry. It reproduces posted CycleSplit to 1 ns.
[Cutting attribution](mold-l12-cutting-attribution.json)

With the latest trimmed L12 geometry, both the merged control and 15c
post 344.755 s of cutting. [L12 machinist view](mold/machinist-level-12.png)

## Planning breakdown

Times are seconds. Field solve is included in fields. Routing, staged
arrival and family ordering are included in final certification and are
shown separately below. Link-side time includes preparation and the
front planner's link, entry and order stages, plus final certification
excluding its engagement replay. Discarded plan and uninstrumented time
are shown separately. Wall-clock samples vary with machine load.
[Per-level timing receipts](plan-times.json)

| Sample | Fields (solve) | Tracing | Checks | Front engagement control | Front engagement replay | Front links, entries, order | Preparation | Final certificate (cut replay) | Discarded plan | Other | Total |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket | 0.184 (0.000) | 0.020 | 0.025 | 0.000 | 0.405 | 0.012 | 0.005 | 0.227 (0.120) | 0.988 | 0.561 | 2.427 |
| Manifold | 0.504 (0.037) | 0.025 | 0.267 | 0.000 | 0.794 | 0.019 | 0.009 | 0.635 (0.265) | 0.000 | 0.505 | 2.757 |
| Mold | 0.401 (0.046) | 0.079 | 0.149 | 0.003 | 0.738 | 0.079 | 0.015 | 1.107 (0.584) | 0.199 | 0.330 | 3.101 |

| Sample | Final routing | Family ordering | Staged arrival | Link side | Total / budget |
| --- | --- | --- | --- | --- | --- |
| Bracket | 0.032 | 0.000 | 0.012 | 0.124 | 2.427 / 3 |
| Manifold | 0.069 | 0.000 | 0.006 | 0.398 | 2.757 / 3 |
| Mold | 0.145 | 0.000 | 0.124 | 0.617 | 3.101 / 5 |

The coarse grid caches certified stations by depth through subsequent
sweeps. The fine raster and bins update only where emitted cuts or native
entries sweep. A* searches the station grid and checks exact swept chords
at its endpoints and on the reconstructed route. The clearance query also caches depth-clipped cutter
capsules per touched bin. Staged arrival tests the most loaded stations
first and uses the existing full-height
sweep proof before copying stock for a trial. A clear original route,
tangent continuation, stay-down proposal and lowest certified lift are
priced using posted exact-stop block time at the operation feeds.

## Remaining gates and visual review

- **Bracket.** Non-cutting gate passed. 0 source omissions and 0 missing canonical posted spans. Total plan passed the 3 s budget. [Posted replay](bracket/after-camcheck.json) · [Gate log](bracket/posted-replay.log) · [Omissions](bracket/omitted-chords.csv) · [Geometric checks](bracket/metrics.json)
- **Manifold.** Non-cutting gate passed. 26 source omissions (L0 3, L2 5, L3 5, L4 3, L5 2, L6 2, L7 6) and 0 missing canonical posted spans. Total plan passed the 3 s budget. [Posted replay](manifold/after-camcheck.json) · [Gate log](manifold/posted-replay.log) · [Omissions](manifold/omitted-chords.csv) · [Geometric checks](manifold/metrics.json)
- **Mold.** Non-cutting gate passed. 5 source omissions (L12 4, L14 1) and 0 missing canonical posted spans. Total plan passed the 5 s budget. [Posted replay](mold/after-camcheck.json) · [Gate log](mold/posted-replay.log) · [Omissions](mold/omitted-chords.csv) · [Geometric checks](mold/metrics.json)

Manifold still has 18 blocked arrivals and eight climb or engagement
rejections. The affected chords lie at the right-hand racetrack cap and
the inner lobe. Mold has five blocked arrivals in the L12 bay and the L14
slot. These are link-side failures. All 31 were already present on the
merged control. The emitted cuts reached decoded NC, and every sample
posted zero fed-link stock contact, wrong-direction cutting and rapid
stock collisions.

The front-side coverage gaps are visible in the Manifold lobes and the
Mold funnels. For example, reachable residue is 1,205.15 mm² at Manifold
L5 versus 154.79 mm² in the kernel, and about 933.0 mm² at Mold L11 versus
170.89 mm² in the kernel. Mold L11 has zero omitted chords, which locates
its coverage gap before link certification. Cleanup and wall ordering
still follows the front's source order where overlapping sweep
dependencies prevent the scheduler from treating the jobs independently.

All 37 machinist views were inspected. Bracket L0–L2 retains the notch
fan, and L3–L6 shows the perimeter progression. Manifold L2–L3 shows the
two lobes and the slot, L4 isolates the slot, L5–L7 shows the trimmed lobe
extensions, and L8–L11 shows the perimeter. Mold L3 and L6 show parallel
exterior returns, L11 and L12 show the bay families and their interrupted
returns, L14 and L15 show the short slot passes, and L16 is empty.

- Bracket [L0–L5](bracket/inspected-levels-1.png) · [L6–L6](bracket/inspected-levels-2.png)
- Manifold [L0–L5](manifold/inspected-levels-1.png) · [L6–L11](manifold/inspected-levels-2.png)
- Mold [L0–L5](mold/inspected-levels-1.png) · [L6–L11](mold/inspected-levels-2.png) · [L12–L17](mold/inspected-levels-3.png)

## Reproduction

Use the Nix development shell with
`XDG_CACHE_HOME=/private/tmp/chipwise-s5-nix-cache`, `cargo -j 8 --offline`,
`RAYON_NUM_THREADS=1` and `RUST_TEST_THREADS=1`. Replay each section dump with
`S5_POST_MODEL` set from `out/run13b/<sample>/posted-model.json` and invoke
`s5 plan target/s5/<sample> out/run15c/<sample> --fronts harmonic-trial`.
Run the focused release `s5_after_camcheck` test with the sample and absolute
output directory, then `s5 compare` for the machinist views. The [focused test
log](focused.log) records the existing planner, evaluation and clearance
checks. The replay used the cached Quiddity mirror from the prior run.

