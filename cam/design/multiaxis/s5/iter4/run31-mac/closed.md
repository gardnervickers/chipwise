# Run 31 · Removal-free scheduled departures

## Departure and approach proof

Run 31 emits added roll-offs, exact retraces and tangent approaches as fed floor travel with zero stock stamps. The router still checks the inflated capsule once the cutter reaches a released station. A failed nominal proof leaves the ordinary linker and lift available. Rapids and all vertical or entry motion use the existing clearance rules.

For a non-retrace chord, the section mask must be clear at true radius. The scheduled 3D proof then needs either the existing inflated whole-cell clearance or the existing full-height swept-strip certificate. The strip certificate proves the nominal end discs by chronological axial access. It covers the intervening rectangle by subdividing it into pieces and requiring each piece to lie fully inside an axially clipped, eroded prior sweep or outside the blank. The rectangle includes the existing posting pad. Exceeding the subdivision or sweep-check limit refuses the proposal. Exact retrace requires a matching emitted straight sweep that covers the full axial interval, nominal section clearance and legal geometry. It stops at the first chord outside the same original pass tag or noncontiguous emitted run, and stays within one cutter radius.

`SectionTravelStock::fed_travel_clear_at_true_radius` is the common nominal section query. The R/64 raster stores one bit per cell centre. A stamped disc clears that bit when it covers the centre, including cells only partially swept. A cell can also remain live when most of its square was swept. Near a regular represented boundary the geometric uncertainty within a cell is its half-diagonal, R/(64√2). On a straight chord the finite stamp spacing adds at most R − √(R² − (R/128)²) of inward scallop. At R = 6 mm these bounds are 0.066291 mm and 0.000183 mm. A sub-cell sliver can disappear entirely from the raster if it contains no sample centre. These are local discretization bounds. The mask cannot bound the missed total area across arbitrary geometry or certify zero physical removal by itself. The continuous scheduled proof or identical full-height retrace covers those slivers within the represented part and sweep geometry.

The only motion hook is the existing `Planned::certify_links` call to `departure::connect` in `motion.rs`. It supplies the retained tail length of the original pass tag, records emitted chord indices and measures the departure stage. The legacy boolean cut certificate returns to its e0541658 implementation. `departure.rs` holds the immutable travel trial. `eval/travel_stock.rs` names and documents the sole nominal section exemption. The posted transfer test lives in `departure/tests.rs`. Split remains gated off.

## Why Run 30 rechecks missed the planar findings

Run 30 checked each added approach against its scheduled 3D stock and a temporary section cut replay. The section trial accumulated earlier chords of the approach. At commit, the approach was stamped into scheduled 3D stock and the section replay. The motion loop set `changed_cut_history` and checked subsequent retained cuts with the updated section replay. A section failure then called `committed_climb`. That check used forward angular bins against the indexed 3D stock and excluded the immediately preceding cutter disc. On acceptance, the section replay stamped the chord with its angular check disabled. This substitutes a sampled 3D angular test for the failed section test. It can support the 3D planner’s own criterion under its sampling and preceding-disc assumptions. It cannot establish the independent section criterion or bound load between probes.

The verifier traced 40 of the 42 new witnesses to that fallback. The other two passed the planner’s section check. All 42 lie on exact baseline cut chords. In the independent oracle, each extra stamped cut can advance the distance clock that converts analytic recent cutter discs to raster cells. The existing posted direction metric samples at chord interval midpoints and requires more than 2° of wrong-side dominance. That metric stayed at zero while the planar oracle reported small opposite-side contact and excess load. Run 31 restricts approaches as well as departures to preserve the previous stock chronology. [Independent verification](/private/tmp/s5-verify30-out/verification.md) · [Witnesses](/private/tmp/s5-verify30-out/witnesses.tsv) · [Planner check trace](/private/tmp/s5-verify30-out/witness-planner-checks.tsv)

The Run 30 omit-stamp replay retained all 42 findings when only roll-off stamps were suppressed. Suppressing approach stamps left 1.794019 mm of wrong-side engagement and 0.146954 mm of additional load. Suppressing both erased all 42. The frozen replay counted 128 live Manifold cell centres removed by roll-offs and zero by approach stamps. Zero sampled cells along an old approach did not certify the continuous volume or prevent its stamps from aging the evaluator's recent-disc cache. [Replay receipts](/private/tmp/s5-verify30-out/stock-replay)

## Whole-schedule gates

Pairs and triples use e0541658, Run 30 and Run 31 in that order. Lifts are committed linker records. Plan time sums the per-level planner wall timers. The six checks in cached production camcheck are engaged link, wrong direction, rapid collisions, entry violations, omitted cut chords and omitted entry chords. The cached binary SHA-256 is `c99bad6e1c81651cb0cb7380291df26b5cbfc17d5bc22b53d4a624125ff6acc3`.

| Sample | Scheduled lifts | Posted non-cutting s | Kernel s | Reachable residue mm² | Plan s | Six zero gates | Camcheck exit |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket | 138 → 114 → 132 | 141.264 → 136.403 → 139.840 | 622.617 | 26.314 → 26.314 → 26.314 | 38.450 → 42.949 → 35.841 | 0/0/0/0/0/0 → 0/0/0/0/0/0 → 0/0/0/0/0/0 | 0 → 0 → 0 |
| Mold | 385 → 246 → 340 | 260.159 → 243.729 → 255.232 | 542.651 | 781.102 → 781.093 → 781.102 | 48.614 → 74.688 → 44.989 | 0/0/0/0/0/0 → 0/0/0/0/0/0 → 0/0/0/0/0/0 | 0 → 0 → 0 |
| Manifold | 1723 → 1115 → 1252 | 986.873 → 794.051 → 891.302 | 844.841 | 1031.616 → 1031.616 → 1031.616 | 210.746 → 225.082 → 200.936 | 0/0/0/0/0/0 → 0/0/0/0/0/0 → 0/0/0/0/0/0 | 101 → 0 → 101 |

All six production safety checks are zero in the three builds. The Run 31 Manifold exit 101 comes from the existing posted non-cutting time assertion. It is 46.461 s slower than the kernel and 95.571 s faster than e0541658. Bracket and Mold exit 0. Run 31 residue matches e0541658 on every level. The one R/64 cell that Run 30 cleared on Mold L3 returns.

The 740 former cut-approach transfers resolve to 497 nominal approaches, one other stay-down connection and 242 lifts. The restriction removes the stock-stamping approach behavior and some of the linked motion that brought Run 30 below the Manifold kernel time. The tagged retrace bound also excludes chords that were eligible in Run 30.

The standard d/e/o/r/f motion gates pass on all 40 variants. Paths, tags and reachable residue match e0541658. The prior kernel-relative coverage count stays 35/40. The controlled posted-stock test passed before the production schedules started. [Standard coupon gate](/private/tmp/s5-run31/candidate/coupons-complete.json)

The literal grep of the planner changes found zero fixture dimensions, sample identities, numbered level predicates or patch coordinates. Fixture names appear in the explicitly parameterized d/o test. The production source diff is empty. All raw schedule and timing receipts are in the scratch run directory. [Literal grep](/private/tmp/s5-run31/literal-grep.log) · [Schedule receipts](/private/tmp/s5-run31/candidate)

### Transfer counts and approach restriction

Roll-only, retrace-only and combined counts below use blocked source discs. The approach count includes any connection with a tangent suffix. Run 30 suffixes were emitted as cuts and Run 31 suffixes are proven fed air. The motion kind accounts for the distinction even where a Run 30 cut happened to remove nothing.

| Sample | Roll-only | Retrace-only | Retrace then roll | Scheduled lifts | Approach suffix count | Approach suffix length mm |
| --- | --- | --- | --- | --- | --- | --- |
| Bracket | 0 → 26 → 8 | 0 → 1 → 0 | 0 → 1 → 1 | 138 → 114 → 132 | 0 → 22 → 7 | 0 → 25.844 → 8.615 |
| Mold | 0 → 108 → 29 | 0 → 13 → 9 | 0 → 9 → 5 | 385 → 246 → 340 | 0 → 121 → 33 | 0 → 140.968 → 31.326 |
| Manifold | 0 → 111 → 85 | 0 → 91 → 6 | 0 → 390 → 362 | 1723 → 1115 → 1252 | 0 → 597 → 457 | 0 → 567.006 → 421.339 |

### Fed air by emitted motion

The independent evaluator calls a contiguous fed run air when more than half of its length has measured engagement below 5°. I assigned each flagged chord span to its actual transfer phase and checked both event totals and the complete fed-length denominator against the evaluator. The cut or entry column is the remaining ordinary low-engagement cutting and entry motion in flagged spans. Its length is needed to reconcile the fed-air total. A zero-removal chord can fall outside the flagged spans when it is grouped with a loaded run. Percentages divide by total fed length in the same sample and build.

| Sample | Build | Retrace | Roll-off | Approach | Ordinary links | Ordinary cut or entry | Total flagged fed air | Total fed length mm |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | baseline | 0.000 mm (0.000%) | 0.000 mm (0.000%) | 0.000 mm (0.000%) | 51.235 mm (0.343%) | 1,344.216 mm (9.005%) | 1,395.451 mm (9.349%) | 14,926.723 |
| Bracket | run30 | 4.687 mm (0.030%) | 12.531 mm (0.079%) | 9.398 mm (0.059%) | 865.317 mm (5.474%) | 1,366.432 mm (8.644%) | 2,258.364 mm (14.286%) | 15,807.689 |
| Bracket | run31 | 0.218 mm (0.001%) | 7.048 mm (0.047%) | 6.265 mm (0.042%) | 45.743 mm (0.306%) | 1,346.335 mm (9.011%) | 1,405.609 mm (9.408%) | 14,941.028 |
| Mold | baseline | 0.000 mm (0.000%) | 0.000 mm (0.000%) | 0.000 mm (0.000%) | 35.511 mm (0.131%) | 8,971.753 mm (33.207%) | 9,007.264 mm (33.339%) | 27,017.365 |
| Mold | run30 | 18.231 mm (0.061%) | 28.977 mm (0.097%) | 25.844 mm (0.087%) | 2,507.618 mm (8.426%) | 9,040.727 mm (30.379%) | 11,621.396 mm (39.051%) | 29,759.526 |
| Mold | run31 | 8.010 mm (0.029%) | 10.181 mm (0.037%) | 5.482 mm (0.020%) | 276.381 mm (1.011%) | 8,990.258 mm (32.881%) | 9,290.311 mm (33.978%) | 27,342.050 |
| Manifold | baseline | 0.000 mm (0.000%) | 0.000 mm (0.000%) | 0.000 mm (0.000%) | 38.214 mm (0.183%) | 5,076.014 mm (24.344%) | 5,114.228 mm (24.527%) | 20,851.097 |
| Manifold | run30 | 895.634 mm (3.682%) | 469.894 mm (1.932%) | 415.073 mm (1.707%) | 1,556.275 mm (6.398%) | 5,254.473 mm (21.603%) | 8,591.349 mm (35.323%) | 24,322.568 |
| Manifold | run31 | 612.644 mm (2.619%) | 399.410 mm (1.707%) | 296.033 mm (1.265%) | 1,101.580 mm (4.709%) | 5,203.590 mm (22.242%) | 7,613.258 mm (32.542%) | 23,394.857 |

### Disposition of run 30 roll-off transfers

Counts pair the original floor endpoints on the same level and inspect the emitted transfer in run 31. A roll-off can depart farther along the same retained pass and retrace through the former endpoint. Where the same tagged pass now continues past that endpoint, I checked its departure to the same landing. Unmatched and ambiguous pairs are shown separately.

| Sample | Run 30 roll-off transfers | Run 31 roll-off | Run 31 retrace | Run 31 retrace then roll | Other stay-down | Lift | Unmatched or ambiguous cut pair |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | 27 | 8 | 0 | 1 | 1 | 17 | 0 |
| Mold | 117 | 29 | 1 | 5 | 1 | 81 | 0 |
| Manifold | 501 | 85 | 0 | 362 | 0 | 54 | 0 |

### Disposition of run 30 cut approaches

Every run 31 approach in the departure hook is a no-removal nominal transfer. The columns report outcomes of the original run 30 cut-approach endpoint pair.

| Sample | Run 30 cut-approach transfers | Run 31 nominal approach | Other stay-down without approach suffix | Lift | Unmatched or ambiguous cut pair |
| --- | ---: | ---: | ---: | ---: | ---: |
| Bracket | 22 | 7 | 1 | 14 | 0 |
| Mold | 121 | 33 | 0 | 88 | 0 |
| Manifold | 597 | 457 | 0 | 140 | 0 |

### Independent angular and removal replay

The material and recent-sweep replay receive the directed cutting and stock-stamping entry chords after evaluator normalization. Ordinary floor Links and Rapids call neither stamp function. I compared the original and new inputs and then compared the numeric independent verdicts at each level.

| Sample | Matching stamp streams by level | Wrong-side mm, e0541658 → run 30 → run 31 | Above-normal unrecorded mm, e0541658 → run 30 → run 31 | Levels with nonidentical numeric verdicts before vs after |
| --- | ---: | ---: | ---: | ---: |
| Bracket | 7/7 | 0.000000000000 → 0.000000000000 → 0.000000000000 | 0.072682340720 → 0.072682340720 → 0.072682340720 | — |
| Mold | 18/18 | 0.000000000000 → 0.000000000000 → 0.000000000000 | 0.000000000000 → 0.000000000000 → 0.000000000000 | — |
| Manifold | 12/12 | 0.000000000000 → 2.283942808174 → 0.000000000000 | 0.339329420329 → 0.486283649503 → 0.339329420329 | — |

| Sample | Retrace chords | Roll-off chords | Approach chords | R/64 live cells touched by their true-radius capsules, sampled discs / full capsule stamps |
| --- | ---: | ---: | ---: | ---: |
| Bracket | 1 | 14 | 11 | 0 / 0 |
| Mold | 16 | 50 | 40 | 0 / 0 |
| Manifold | 1626 | 474 | 538 | 0 / 0 |

The independent replay found no new angular witnesses that required the fixed-path omission experiment. Accepted transfer branches contain only Link or Rapid chords, which never enter the stock-stamping branch. [Per-level stock replay](/private/tmp/s5-run31/replay/trace.json)

Every run 31 retrace lies within one emitted pass tag when matched by its exact reversed chord indices. [Motion and stamp audit](/private/tmp/s5-run31/replay/audit.json)

### Mold planning profile

Mold planning rose 48.614 → 74.688 s in Run 30 (+26.074 s, 53.6%). Scheduled link certification accounts for the increase. Its wall time rose 4.199 → 31.020 s, while the pre-link component fell 44.416 → 43.668 s. In Run 31, planning took 44.989 s, including 1.108 s in the measured removal-free departure trials.

These wall timers are nested. The ordinary route and entry timers time the original linker, so they exclude the added departure trials. The dedicated departure timer first appears in Run 31.

| Mold timer, s | e0541658 | Run 30 | Run 31 |
| --- | ---: | ---: | ---: |
| Plan wall time | 48.614 | 74.688 | 44.989 |
| Before scheduled link certification | 44.416 | 43.668 | 40.316 |
| ↳ Fields | 0.386 | 0.382 | 0.361 |
| ↳ Planning checks | 1.823 | 1.750 | 1.620 |
| ↳ Planning engagement replay | 10.462 | 10.141 | 9.251 |
| Scheduled link certification | 4.199 | 31.020 | 4.674 |
| ↳ Departure trials | — | — | 1.108 |
| ↳ Existing route timer | 0.856 | 0.372 | 0.600 |
| ↳ Cut replay | 0.664 | 0.677 | 0.615 |
| ↳ Existing entry timer | 0.681 | 0.296 | 0.493 |

Run 30 added 20.136 s inside scheduled certification on L11 and L12, 75.1% of the stage increase. L6 added 3.248 s for four accepted departures. L13–L15 added 1.166 s with zero acceptances.

| Mold level | Scheduled link certification, s e0541658 → Run 30 → Run 31 | Run 31 departure trial s | Accepted transfers e0541658 → Run 30 → Run 31 |
| --- | ---: | ---: | ---: |
| 0 | 0.024 → 0.030 → 0.030 | 0.014 | 0 → 0 → 0 |
| 1 | 0.040 → 0.062 → 0.064 | 0.040 | 0 → 0 → 0 |
| 2 | 0.003 → 0.004 → 0.004 | 0.000 | 0 → 0 → 0 |
| 3 | 0.396 → 2.524 → 0.472 | 0.109 | 0 → 21 → 9 |
| 4 | 0.005 → 0.049 → 0.027 | 0.023 | 0 → 0 → 0 |
| 5 | 0.006 → 0.025 → 0.007 | 0.004 | 0 → 2 → 2 |
| 6 | 0.985 → 4.233 → 0.948 | 0.088 | 0 → 4 → 0 |
| 7 | 0.002 → 0.002 → 0.002 | 0.000 | 0 → 0 → 0 |
| 8 | 0.004 → 0.004 → 0.003 | 0.000 | 0 → 0 → 0 |
| 9 | 0.003 → 0.003 → 0.003 | 0.000 | 0 → 0 → 0 |
| 10 | 0.003 → 0.003 → 0.003 | 0.000 | 0 → 0 → 0 |
| 11 | 0.775 → 10.466 → 0.989 | 0.370 | 0 → 69 → 21 |
| 12 | 1.879 → 12.324 → 2.054 | 0.442 | 0 → 36 → 6 |
| 13 | 0.028 → 0.435 → 0.025 | 0.006 | 0 → 0 → 0 |
| 14 | 0.002 → 0.404 → 0.002 | 0.001 | 0 → 0 → 0 |
| 15 | 0.002 → 0.359 → 0.002 | 0.000 | 0 → 0 → 0 |
| 16 | 0.000 → 0.000 → 0.000 | 0.000 | 0 → 0 → 0 |
| 17 | 0.041 → 0.093 → 0.038 | 0.011 | 0 → 7 → 7 |

The independent Run 30 repeat shows the same stage attribution. Total plan wall time rose 54.087 → 85.178 s and scheduled certification 4.403 → 35.784 s. Process elapsed rose 89.14 → 139.60 s. User CPU rose 85.76 → 121.35 s and system CPU 1.11 → 15.37 s. The extra 49.85 s of process CPU accounts for nearly all of the 50.46 s elapsed growth despite concurrent jobs. [Independent timing](/private/tmp/s5-verify30-out/verification.md)

Run 30 cloned the chronological column raster, sweep vectors and indices, section mask and cut replay for each provisional roll-off, then stamped and probed trial cuts. The cloned stock query caches started cold. Run 31 trials borrow the existing stock and section, avoid all provisional stamps, and price a lift only after finding a possible removal-free route. The uninstrumented Run 30 timers do not divide its departure cost among the copies, stamps, angular probes and added route search. [Raw stage receipts](/private/tmp/s5-run31/performance)

### Posted transfer test on the d and o twins

The test generates all twins with the normal coupon command, then finds a legal swath in each original twin section. Two prior floor rails seed the posted stock. The final chord of the test pass extends beyond their inflated clearance. When the source chord has no containing pass tag, the test confirms that the transfer declines it and that the normal lifted path is available. With the source chord in the current tag, the real departure connector returns one exact reverse chord and a cleared stay-down link to the original next cut. [Test source](../../../../../spikes/s5-front/src/plan/wavefront/departure/tests.rs) · [Focused test log](/private/tmp/s5-run31/coupon-transfer/transfer-test.log)

| Twin | d lifts / retrace mm | o lifts / retrace mm | Exact reversal and zero-removal proof |
| --- | ---: | ---: | --- |
| Base | 1 → 0 / 2.100 | 1 → 0 / 2.100 | Pass |
| Rotate | 1 → 0 / 2.100 | 1 → 0 / 2.100 | Pass |
| Shift | 1 → 0 / 2.100 | 1 → 0 / 2.100 | Pass |
| Mirror | 1 → 0 / 2.100 | 1 → 0 / 2.100 | Pass |
| 2× | 1 → 0 / 4.200 | 1 → 0 / 4.200 | Pass |
| Wall-plus | 1 → 0 / 2.100 | 1 → 0 / 2.100 | Pass |
| Wall-minus | 1 → 0 / 2.100 | 1 → 0 / 2.100 | Pass |
| Dump | 1 → 0 / 2.100 | 1 → 0 / 2.100 | Pass |

The accepted connector has zero engaged links, wrong-side cut motion, rapid collisions, entry violations, omitted next cuts and omitted native entries in each test. Those assertions cover the controlled transfer. The cached production camcheck six-gate replay is reported on the frozen samples.

### Supplemental whole-coupon schedules with a synthetic posted blank

This scratch replay supplies a rectangular posted blank bounded by the coupon stock polygon. The replay runs the full coupon schedule, including its normal plan, posted-stock linker and independent section evaluation. The old planar link verifier still uses the inflated radius on certified true-radius passes. The last column shows its hits separately from geometric, angular, rapid and omission checks. [Raw receipts](/private/tmp/s5-run31/coupon-transfer/full-posted)

| Coupon | Variant | Scheduled lifts | Departure transfers | Exact retraces / chords | Retrace mm | Independent angular and omission findings | Inflated link hits |
| --- | --- | ---: | ---: | ---: | ---: | --- | ---: |
| d | base | 66 | 8 | 2 / 11 | 4.279 | Zero | 10 |
| d | rotate | 67 | 6 | 0 / 0 | 0.000 | Zero | 0 |
| d | shift | 66 | 8 | 2 / 11 | 4.279 | Zero | 10 |
| d | mirror | 61 | 11 | 1 / 6 | 2.232 | Zero | 5 |
| d | double | 65 | 9 | 3 / 19 | 15.745 | Zero | 17 |
| d | wall-plus | 87 | 10 | 4 / 13 | 5.028 | Zero | 12 |
| d | wall-minus | 66 | 14 | 0 / 0 | 0.000 | Zero | 0 |
| d | dump | 86 | 10 | 4 / 13 | 5.029 | Zero | 12 |
| o | base | 247 | 45 | 40 / 41 | 4.465 | Zero | 40 |
| o | rotate | 224 | 56 | 48 / 52 | 5.858 | Zero | 49 |
| o | shift | 247 | 45 | 40 / 41 | 4.465 | Zero | 40 |
| o | mirror | 260 | 31 | 28 / 33 | 3.617 | Zero | 29 |
| o | double | 245 | 47 | 42 / 51 | 14.380 | Zero | 47 |
| o | wall-plus | 245 | 11 | 9 / 23 | 2.837 | Zero | 19 |
| o | wall-minus | 218 | 55 | 38 / 47 | 7.115 | 194 omitted cuts, 0.092263 mm above normal | 45 |
| o | dump | 247 | 41 | 31 / 50 | 7.888 | 6 omitted cuts | 41 |

e0541658 had the same six omitted cuts on o dump and the same 194 omitted cuts and 0.09226253653753906 mm above-normal finding on o wall-minus. Their ordered original cut and entry chords are identical under the two builds. Scheduled lifts fall from 288 to 247 on dump and 273 to 218 on wall-minus. [Baseline receipts](/private/tmp/s5-run31/coupon-transfer/posted-baseline-fails.log)

### Residue and planning time by level

#### Bracket

| Level | Kernel residue mm² | Reachable residue mm² | Scheduled lifts | Plan s |
| --- | --- | --- | --- | --- |
| 0 | 17.262 | 8.771 → 8.771 → 8.771 | 37 → 35 → 37 | 13.508 → 15.041 → 13.236 |
| 1 | 14.959 | 8.771 → 8.771 → 8.771 | 36 → 32 → 36 | 6.673 → 7.729 → 5.932 |
| 2 | 13.975 | 8.771 → 8.771 → 8.771 | 25 → 18 → 24 | 2.412 → 3.678 → 2.192 |
| 3 | 0.000 | 0.000 → 0.000 → 0.000 | 14 → 10 → 13 | 1.006 → 1.041 → 0.897 |
| 4 | 0.000 | 0.000 → 0.000 → 0.000 | 13 → 10 → 11 | 1.025 → 1.247 → 0.898 |
| 5 | 0.000 | 0.000 → 0.000 → 0.000 | 12 → 8 → 10 | 13.663 → 14.038 → 12.539 |
| 6 | 0.000 | 0.000 → 0.000 → 0.000 | 1 → 1 → 1 | 0.164 → 0.175 → 0.145 |

#### Mold

| Level | Kernel residue mm² | Reachable residue mm² | Scheduled lifts | Plan s |
| --- | --- | --- | --- | --- |
| 0 | 0.000 | 10.195 → 10.195 → 10.195 | 7 → 7 → 7 | 0.093 → 0.098 → 0.097 |
| 1 | 0.000 | 9.088 → 9.088 → 9.088 | 11 → 11 → 11 | 0.133 → 0.154 → 0.156 |
| 2 | 0.000 | 0.000 → 0.000 → 0.000 | 1 → 1 → 1 | 0.038 → 0.038 → 0.038 |
| 3 | 47.294 | 100.037 → 100.028 → 100.037 | 62 → 41 → 53 | 7.671 → 9.766 → 7.691 |
| 4 | 0.000 | 66.823 → 66.823 → 66.823 | 5 → 5 → 5 | 0.056 → 0.104 → 0.078 |
| 5 | 0.000 | 13.482 → 13.482 → 13.482 | 6 → 4 → 4 | 0.051 → 0.073 → 0.053 |
| 6 | 0.000 | 0.000 → 0.000 → 0.000 | 36 → 32 → 36 | 8.987 → 12.345 → 8.229 |
| 7 | 0.000 | 12.639 → 12.639 → 12.639 | 1 → 1 → 1 | 0.024 → 0.025 → 0.022 |
| 8 | 0.000 | 0.000 → 0.000 → 0.000 | 1 → 1 → 1 | 0.040 → 0.039 → 0.035 |
| 9 | 0.009 | 0.000 → 0.000 → 0.000 | 1 → 1 → 1 | 0.024 → 0.023 → 0.021 |
| 10 | 0.009 | 2.707 → 2.707 → 2.707 | 1 → 1 → 1 | 0.017 → 0.017 → 0.015 |
| 11 | 170.886 | 344.962 → 344.962 → 344.962 | 124 → 55 → 103 | 19.163 → 28.992 → 17.237 |
| 12 | 122.625 | 209.153 → 209.153 → 209.153 | 107 → 71 → 101 | 11.716 → 21.246 → 10.771 |
| 13 | 5.335 | 7.436 → 7.436 → 7.436 | 5 → 5 → 5 | 0.147 → 0.547 → 0.135 |
| 14 | 3.322 | 3.788 → 3.788 → 3.788 | 4 → 4 → 4 | 0.042 → 0.440 → 0.038 |
| 15 | 0.791 | 0.791 → 0.791 → 0.791 | 4 → 4 → 4 | 0.026 → 0.380 → 0.023 |
| 16 | 0.000 | 0.000 → 0.000 → 0.000 | 0 → 0 → 0 | 0.009 → 0.008 → 0.008 |
| 17 | 0.000 | 0.000 → 0.000 → 0.000 | 9 → 2 → 2 | 0.377 → 0.393 → 0.342 |

#### Manifold

| Level | Kernel residue mm² | Reachable residue mm² | Scheduled lifts | Plan s |
| --- | --- | --- | --- | --- |
| 0 | 40.289 | 47.039 → 47.039 → 47.039 | 129 → 106 → 112 | 4.143 → 4.863 → 4.304 |
| 1 | 2.549 | 0.000 → 0.000 → 0.000 | 115 → 89 → 96 | 3.734 → 4.496 → 3.828 |
| 2 | 184.535 | 224.578 → 224.578 → 224.578 | 288 → 225 → 237 | 46.970 → 49.004 → 42.159 |
| 3 | 190.696 | 231.750 → 231.750 → 231.750 | 280 → 188 → 209 | 49.127 → 50.750 → 44.931 |
| 4 | 22.931 | 26.367 → 26.367 → 26.367 | 9 → 6 → 8 | 0.073 → 0.121 → 0.072 |
| 5 | 154.793 | 169.541 → 169.541 → 169.541 | 288 → 162 → 202 | 34.176 → 36.755 → 33.819 |
| 6 | 188.288 | 168.390 → 168.390 → 168.390 | 282 → 156 → 184 | 34.801 → 37.491 → 34.332 |
| 7 | 170.367 | 163.775 → 163.775 → 163.775 | 289 → 169 → 190 | 37.163 → 40.901 → 36.950 |
| 8 | 0.000 | 0.044 → 0.044 → 0.044 | 10 → 4 → 4 | 0.119 → 0.164 → 0.117 |
| 9 | 0.000 | 0.044 → 0.044 → 0.044 | 11 → 4 → 4 | 0.147 → 0.186 → 0.142 |
| 10 | 0.000 | 0.044 → 0.044 → 0.044 | 11 → 3 → 3 | 0.144 → 0.175 → 0.141 |
| 11 | 0.000 | 0.044 → 0.044 → 0.044 | 11 → 3 → 3 | 0.149 → 0.175 → 0.141 |
