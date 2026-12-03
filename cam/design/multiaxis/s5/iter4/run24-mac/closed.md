# S5 run 24 · closed wavefront regions

The reference planner for the run 24 changes is the exact-wall parent `20a14451`. The replayed candidate starts from the merged checkpoint `2ec95c4d`. The comparison tables use the frozen run 23 receipts. Every replay uses one Rayon worker. Plan times are wall time on the shared host.

## Manifold gates and residue

In run 23, production replay omitted 759 cut chords each on L2 and L3. Mapping all omitted endpoints to the unmodified run 23 precertification paths identifies 60 one-way-offset passes on each level. The first affected source ranges are 1353–1370 and 1761–1778, respectively. Their first omitted starts were at approximately (20.834, 34.685) mm. The planner had used its local live bank to choose an arrival. Under committed scheduled stock, the first passes in these runs lost their certified arrivals and later chords could no longer rely on those sweeps. One preceding L2 chord, 1305, measured 52.0° in section replay against a 50.130° ceiling. The first failed axial destination on L2 was (28.575, 31.029) mm. The plan now checks the arrival against the chronological scheduled stock and checks the loaded prefix against the section replay before committing it. A refused prefix leaves a measured gap. Schedule transfer routing for closed regions requires a cleared swept capsule for fed links.

| Replay | Kernel residue mm² | Run 23 residue mm² | Run 24 residue mm² | Independent fed-link contacts | Wrong-direction mm | Rapid collisions | Omitted cut / entry | X | Plan s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| L5 isolated | 154.793 | 332.921 | 195.776 | 152 → 0 | 0.000 | 0 | 0 / 0 | 2 → 0 | 6.203 → 6.871 |
| L6 isolated | 188.288 | 333.606 | 194.106 | 167 → 0 | 0.000 | 0 | 0 / 0 | 2 → 0 | 6.210 → 6.719 |
| Whole schedule | 954.448 | 3098.039 | 2003.669 | — | 0.000 posted | 0 posted | 1518 → 0 / 0 posted | — | 52.243 |

Cached production camcheck exited 0. Posted fed-link contact was 0.000 mm. The replay measured 0 contact witnesses and found floor cutting on 12/12 levels. The whole-schedule residue column comes from tagged section replay. Production source, manifests, posts, replay model and STEP inputs match `4605c8c2`. The whole-schedule executable is `/private/tmp/chipwise-run20b-perf/cam-target/release/deps/chipwise_cam-fb661380b5ec815f`.

| Whole schedule posted time, s | Kernel | Run 23 | Run 24 |
| --- | ---: | ---: | ---: |
| Cycle | 2601.596 | 1593.552 | 2212.728 |
| Cutting | 1339.354 | 1097.823 | 1281.454 |
| Fed links plus rapids | 844.841 | 352.302 | 787.848 |
| Entry | 417.401 | 143.426 | 143.426 |

- L5 bridge at (41.672, 22.547) leaves 98.684 mm² after `engagement above normal ceiling`.
- L5 bridge at (42.328, 51.516) leaves 97.550 mm² after `engagement above normal ceiling`.
- L6 bridge at (41.578, 22.547) leaves 98.868 mm² after `engagement above normal ceiling`.
- L6 bridge at (42.234, 51.422) leaves 95.722 mm² after `engagement above normal ceiling`.

## Coupon acceptance

The independent R/64 raster supplies reachable residue. The absolute limit is the larger of 0.5% of reachable stock and 1 mm² at nominal scale. The double variant uses physical mm² and a fourfold floor. Relative residue spread uses the 1 mm² nominal-scale twin tolerance. Zero gates list fed-link contact chords, wrong-direction mm, rapid collision chords and posted omissions in that order. The planar coupon replay cannot measure posted omissions, shown as —. X counts same-family proper crossings. Status also requires geometry and finishing checks, with the exact-wall parent’s raw protected-overlap counts retained for the deliberate wall perturbation and dump where the candidate adds none.

### d-off-centre-rectangle

| Variant | Residue run 23 → 24 / gate, mm² | Zero gates run 23 → 24 | X run 23 → 24 | Plan s run 23 → 24 | Result |
| --- | ---: | --- | ---: | ---: | --- |
| base | 2.188 → 1.239 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.944 → 1.074 | pass |
| rotate | 2.188 → 1.239 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.930 → 1.084 | pass |
| shift | 2.188 → 1.239 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.938 → 1.062 | pass |
| mirror | 2.180 → 1.257 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.938 → 1.011 | pass |
| double | 8.754 → 4.957 / 26.214 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.946 → 1.071 | pass |
| wall-plus | 2.188 → 1.274 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.940 → 1.086 | pass |
| wall-minus | 2.742 → 1.863 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 1.179 → 1.505 | pass |
| dump | 2.197 → 1.564 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.956 → 1.107 | pass |

8/8 variants clear the coupon gate.

The exact-wall parent mirror at 5.968 mm² had a 3.964 mm² corner patch. The replay-frame crossing check retains usable approaches that the interrupted build rejected with a near-touch approximation. The terminal wedge cuts part of the remaining corner stock.

[Exact-wall parent base view](d/before.png) · [Run 24 base view](d/after.png)

### e-one-boss

| Variant | Residue run 23 → 24 / gate, mm² | Zero gates run 23 → 24 | X run 23 → 24 | Plan s run 23 → 24 | Result |
| --- | ---: | --- | ---: | ---: | --- |
| base | 787.755 → 125.367 / 9.367 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 2.363 → 6.220 | fail |
| rotate | 787.755 → 125.367 / 9.367 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 2.377 → 6.008 | fail |
| shift | 787.755 → 125.367 / 9.367 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 2.383 → 6.103 | fail |
| mirror | 784.107 → 187.049 / 9.367 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 2.783 → 6.934 | fail |
| double | 3151.020 → 501.469 / 37.468 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 2.355 → 6.164 | fail |
| wall-plus | 787.913 → 184.008 / 9.367 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 2.361 → 7.429 | fail |
| wall-minus | 821.566 → 159.495 / 9.367 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 3.035 → 8.278 | fail |
| dump | 795.639 → 140.643 / 9.367 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 1.738 → 4.390 | fail |

0/8 variants clear the coupon gate.

Relocated helix counts in variant order are 2, 2, 2, 2, 2, 2, 2, 2. A nominal legal-centre separation of 0.171 mm blocks a continuous legal floor link, even where the cutter swaths overlap. Wall-minus and dump can preserve a sub-resolution neck in the raw polygons. Entry search uses the existing inset and legal lattice edges to resolve its machining regions. The descent itself is replayed with the existing entry geometry checks on the original domain.

Base engagement ceilings are 50.130° normal and 56.966° finishing, subject to the finishing-length budget.

- (42.141, 37.172) mm, 64.239 mm², `engagement above normal ceiling`.
- (42.141, 10.734) mm, 59.643 mm², `engagement above normal ceiling`.

### o-boss-bridge

| Variant | Residue run 23 → 24 / gate, mm² | Zero gates run 23 → 24 | X run 23 → 24 | Plan s run 23 → 24 | Result |
| --- | ---: | --- | ---: | ---: | --- |
| base | 189.686 → 186.390 / 9.564 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 3.773 → 5.095 | fail |
| rotate | 189.686 → 186.390 / 9.564 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 3.770 → 5.075 | fail |
| shift | 189.686 → 186.390 / 9.564 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 3.803 → 5.072 | fail |
| mirror | 188.429 → 186.319 / 9.564 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 5.358 → 7.801 | fail |
| double | 758.742 → 745.559 / 38.255 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 3.787 → 5.069 | fail |
| wall-plus | 190.793 → 186.680 / 9.563 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 3.911 → 5.097 | fail |
| wall-minus | 220.052 → 216.237 / 9.565 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 4.528 → 8.381 | fail |
| dump | 231.688 → 198.606 / 9.564 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 3.233 → 4.609 | fail |

0/8 variants clear the coupon gate.

Base engagement ceilings are 50.130° normal and 56.966° finishing, subject to the finishing-length budget.

- (35.859, 9.422) mm, 93.841 mm², `engagement above normal ceiling`.
- (36.047, 38.578) mm, 90.457 mm², `engagement above normal ceiling`.

### r-boss-wall-corner

| Variant | Residue run 23 → 24 / gate, mm² | Zero gates run 23 → 24 | X run 23 → 24 | Plan s run 23 → 24 | Result |
| --- | ---: | --- | ---: | ---: | --- |
| base | 68.810 → 64.521 / 3.578 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.919 → 1.250 | fail |
| rotate | 68.810 → 64.521 / 3.578 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.913 → 1.249 | fail |
| shift | 68.810 → 64.521 / 3.578 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.915 → 1.249 | fail |
| mirror | 63.185 → 61.198 / 3.578 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.758 → 1.016 | fail |
| double | 275.238 → 258.082 / 14.312 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.919 → 1.255 | fail |
| wall-plus | 63.554 → 66.612 / 3.577 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.983 → 1.243 | fail |
| wall-minus | 73.512 → 71.851 / 3.579 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.883 → 1.627 | fail |
| dump | 87.662 → 70.576 / 3.578 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.590 → 1.148 | fail |

0/8 variants clear the coupon gate.

Base engagement ceilings are 50.130° normal and 56.966° finishing, subject to the finishing-length budget.

- (33.984, 17.297) mm, 57.252 mm², `engagement above normal ceiling`.
- (27.328, 40.641) mm, 6.196 mm², `engagement above normal ceiling`.

### f-two-bosses

| Variant | Residue run 23 → 24 / gate, mm² | Zero gates run 23 → 24 | X run 23 → 24 | Plan s run 23 → 24 | Result |
| --- | ---: | --- | ---: | ---: | --- |
| base | 45.132 → 33.539 / 9.524 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 1 → 0 | 2.791 → 3.914 | fail |
| rotate | 45.132 → 33.539 / 9.524 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 1 → 0 | 2.844 → 3.914 | fail |
| shift | 45.132 → 33.539 / 9.524 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 1 → 0 | 2.954 → 3.908 | fail |
| mirror | 45.132 → 32.862 / 9.524 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 1 → 0 | 2.910 → 3.977 | fail |
| double | 180.527 → 134.156 / 38.095 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 1 → 0 | 3.038 → 3.906 | fail |
| wall-plus | 44.886 → 32.115 / 9.523 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 1 → 0 | 2.876 → 3.989 | fail |
| wall-minus | 38.540 → 34.040 / 9.525 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 3.063 → 5.138 | fail |
| dump | 78.486 → 31.465 / 9.524 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 1.402 → 2.555 | fail |

0/8 variants clear the coupon gate.

Base engagement ceilings are 50.130° normal and 56.966° finishing, subject to the finishing-length budget.

- (42.703, 7.922) mm, 7.726 mm², `engagement above normal ceiling`.
- (29.484, 40.172) mm, 5.722 mm², `engagement above normal ceiling`.
- (42.328, 39.891) mm, 5.484 mm², `engagement above normal ceiling`.
- (29.672, 8.109) mm, 5.423 mm², `engagement above normal ceiling`.

## Protected regression checks

Bracket L0–L6 match the exact-wall parent byte for byte in path, pass/lead/link tags, exceptions, finishing stretches and incoming transfers. The exact-wall parent already changes those paths from the pre-wall run 23 reference.

75/96 protected variant paths match the exact-wall parent byte for byte. 0 measured regressions against that parent.

The older pre-wall comparison still contains inherited differences. Bracket differs on all seven levels from `dc72b11b`. Representative coupon changes from that reference include i dump at 165.788 → 172.362 mm², l dump at 0.149 → 20.707 mm², n dump at 23.599 → 142.304 mm², and three k mirror contacts. The exact-wall parent already shows those regressions. A second d mirror replay with the final executable reproduced the serialized path and tags byte for byte.

## Wedge interface

`wedge::certify(planner: &mut Planner<'_>, run: &[Point], finishing: bool) -> Outcome`

Supply the directed wall run or interior approach piece in climb order. The planner supplies the live stock, legal geometry, normal and finishing ceilings, and finishing length budget. The run starts cutting from its own cleared approach and may keep a certified loaded prefix when the tip stops it. The returned trial has undergone the travel and scheduled arrival checks. The caller chooses the family, commits the trial and records the localized leftover location, area and reason. Use `wedge::withdraw(planner, &committed_run)` to retrace clear chords while the inflated capsule remains clear, then retract axially.

## Source scope and receipts

The fixture-literal scan of added source against `20a14451` found zero occurrences of `114`, `84`, `104`, `74`, `8.4`, `16.8`, hard-coded level indices or literal XY pairs. Cutter radius, step and the existing geometry and clearance checks drive the search. The declared tolerance-band work remains with the box.

- Focused release spike tests reported 35 passed, 0 failed, 1 ignored.
- Focused release spike tests reported 24 passed, 0 failed, 1 ignored.

| Planner file from the exact-wall parent | Added | Removed |
| --- | ---: | ---: |
| `eval.rs` | 2 | 1 |
| `eval/frame.rs` | 3 | 3 |
| `eval/leads.rs` | 14 | 5 |
| `main.rs` | 9 | 4 |
| `plan/mod.rs` | 19 | 4 |
| `plan/motion.rs` | 13 | 9 |
| `plan/wavefront/arrival.rs` | 112 | 0 |
| `plan/wavefront/chart.rs` | 20 | 6 |
| `plan/wavefront/closed.rs` | 49 | 3 |
| `plan/wavefront/closed_corner.rs` | 102 | 15 |
| `plan/wavefront/closed_entry.rs` | 223 | 0 |
| `plan/wavefront/entry_seed.rs` | 5 | 1 |
| `plan/wavefront/mod.rs` | 28 | 0 |
| `plan/wavefront/poisson.rs` | 8 | 0 |
| `plan/wavefront/wedge.rs` | 134 | 0 |
| `plan/wavefront/crossings.rs` | 47 | 0 |

Paths and tagged replays are in `/private/tmp/s5-run24/final-regression/` and `/private/tmp/s5-run24/manifold-*-final/`.

