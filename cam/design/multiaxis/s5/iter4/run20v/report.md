# S5 run 20v — variable-level front

**Drop.** Bracket L5 went from 72.921% below half aim, 79.818 s posted cutting and zero reachable residue to zero lateral cutting and 681.328 mm² of reachable residue. With zero cut length the below-half-aim share is undefined. Production camcheck also reported L5 missing. The candidate fails the coverage condition and provides no evidence of reaching the 45% load target.

The experiment is in `442bd7bc`. Set `S5_VARIABLE_FRONT=1` with `s5 plan … --fronts wavefront` to select it. The scalar path is the default. With the flag unset, the a, b and n base paths and motion tags match the scalar baseline at `399cb11e`. The cancelled run 19h scalar level-choice experiments were excluded from the baseline. [Variable-front source](../../../../../spikes/s5-front/src/plan/wavefront/variable_front.rs)

## Round 2 coupon identity and coverage

The first round tapered every open interval at both ends. Round 2 recognizes where a sampled bank crosses an open stock face, carries the interior advance into the exit zone, and extends along a tangent into air or a cleared swath. A forced end uses an envelope from a one-tool-radius arc back to the cleared bank. The uniform test uses the live interior after excluding the exit zones. It treats the larger of 4% and two stock-raster pitches as measurement uncertainty, and reuses scalar geometry when the measured advances fit within that spread. This supplied the scalar identity on all eight a variants, including the dump and ±1 µm wall variants. The paths, pass and lead tags, and certification exceptions match exactly. [Round 1 receipts](early-coupons.csv) · [Round 2 receipts](round2-coupons.csv)

| Coupon | Exact path and tags | Below half aim, eight-variant length-weighted | Base cutting s | Base reachable residue mm² | Base same-family crossings | Base unexcepted tiny |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| a | 8/8 | 9.815% → 9.815% | 5.465 → 5.465 | 0 → 0 | 0 → 0 | 0 → 0 |
| b | 0/8 | 12.831% → 43.556% | 29.057 → 2.687 | 0 → 1,261.283 | 0 → 0 | 0 → 10 |
| n | 0/8 | 42.133% → 26.834% | 35.591 → 36.874 | 0 → 327.753 | 0 → 55 | 2 → 83 |

The double variant contributes at half its measured length to each weighted percentage. All ramps and leads count. The a/b/n aggregate moved from 27.164% to 23.897%, with b contributing very little cut length after the change. On b, the initial closed bank measured 1.364–5.400 mm across the straight stretches and the convex corners. Its local retries failed to preserve the ring, so the expected near-identity did not hold. On n, lower below-half share came with a large coverage loss. Round 2 counted zero uncleared travel chords on all 24 coupon variants, including n dump, which also had 1.012 mm over the unrecorded normal ceiling and 0.926 mm over the finishing ceiling. No separate n travel repair was made. [b machinist view](b-machinist.png) · [n machinist view](n-machinist.png)

| Coupon | Early wall recovery | Split-lap recovery | Wedge |
| --- | ---: | ---: | ---: |
| a | 8 → 8 | 0 → 0 | 0 → 0 |
| b | 8 → 0 | 0 → 0 | 0 → 57 |
| n | 48 → 15 | 24 → 14 | 0 → 3 |

Counts are across all eight variants. Early and split counts overlap for early split-lap runs. The flagged trial lost coverage, so the existing finishers remain in the default planner.

## Focused production sections

Each selected section replay starts with the same frozen chronological scalar prefix, the production posting model and the incoming transfer. The scalar setup was checked against the full scalar schedule and reproduced the emitted path and tags exactly at all three target levels. Independent comparison replays each emitted path against its section raster. The production harness posts the seeded prefix and target with an intentionally empty suffix, so its whole-schedule result includes missing suffix levels. The target-level receipt separately includes presence, cutting seconds, removed area, contacts, collisions and omissions. Full scalar Bracket and Mold both passed production camcheck. [Section results](section-results.csv)

| Section | Below half aim | Evaluator cutting s | Posted cutting s | Reachable residue mm² | Same-family crossings | Unexcepted tiny |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket L3 | 41.864% → 51.184% | 32.770 → 6.189 | 78.524 → 20.632 | 0 → 1,308.393 | 1 → 0 | 4 → 48 |
| Bracket L5 | 72.921% → undefined | 33.184 → 0 | 79.818 → 0 | 0 → 681.328 | 1 → 0 | 3 → 0 |
| Mold L11 | 34.156% → 29.385% | 108.124 → 7.163 | 388.067 → 16.293 | 346.447 → 4,049.736 | 180 → 0 | 163 → 22 |

All three candidate targets had zero independent uncleared travel chords, illegal centre chords and protected overlaps. Posted removal fell from 1,548.125 to 202.625 mm² on Bracket L3, from 1,548.125 to zero on L5 and from 4,463.688 to 756.750 mm² on Mold L11. Production found zero target contacts, rapid collisions or omissions among emitted cut or entry chords. L5 failed the target-level presence gate because no cutting was emitted. The L3 and L11 whole-harness failures were confined to the empty suffix. [Bracket L3 machinist view](bracket-l3-machinist.png)

Each pass-type percentage is the share of that type's own cut length below half aim. A dash indicates that neither run cut that type. The receipt also gives the contribution of each pass type to the whole-section share. [Pass-type load](pass-load.csv)

| Section | Spiral continuation | Interior ring | Open front | Wall run | Lead |
| --- | ---: | ---: | ---: | ---: | ---: |
| Bracket L3 | — | 77.587% → absent | 38.193% → absent | 9.131% → 97.416% | 45.314% → 20.028% |
| Bracket L5 | — | 100.000% → absent | 49.057% → absent | 80.337% → absent | 94.740% → absent |
| Mold L11 | — | — | 25.802% → absent | 19.337% → 31.379% | 66.442% → 25.333% |

| Section | Early wall recovery | Split-lap recovery | Wedge | Refused scalar trials | Variable local retries | Recorded component gaps |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket L3 | 6 → 0 | 3 → 26 | 0 → 5 | 0 → 0 | 64 | 0 → 1 |
| Bracket L5 | 6 → 0 | 3 → 0 | 0 → 0 | 0 → 0 | 69 | 0 → 1 |
| Mold L11 | 3 → 2 | 3 → 18 | 0 → 0 | 138 → 0 | 194 | 18 → 4 |

Finisher and refusal counts come from the planner attempt selected for emission. A scalar refusal is a rejected level trial. A recorded component gap is where the planner retired the remaining component after exhausting its available passes.

On L5 the candidate found a bank with two apparent open ends and raw advances of 1.800–5.400 mm. The full-advance tangent rays did not reach clearance. The forced rolls then repeatedly reached bank stations which failed the cleared-arrival check against scheduled stock. Lowering the adjacent advance shifted the attempted arrival along the same bank and the component eventually retired. The offset traced from the distance raster did not supply a sufficiently clear bank there. On Mold L11 the four remaining component gaps and disappearance of open cuts leave the two-pinch acceptance target unresolved. Fewer crossings on these levels accompany the loss of coverage.

Two focused variable-front unit tests passed in the project Nix shell. No full source check or full candidate schedule was run after the drop. The remaining proof order, including l mirror, was conditional on survival.
