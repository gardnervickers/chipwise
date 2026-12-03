# S5 run 22t search measurement

The baseline is 401b85c8 with the frozen Bracket and Mold sections, the run 15d posted-stock models, and the three experimental flags off. The scratch probe observes planning, posted pass remapping and the existing closed-region inventory sites. The traced paths and all 25 sets of non-timing annotations matched the verified baseline. The source probe applies to a scratch copy. [Probe patch](search-probe.patch)

| Sample | Level attempts / levels | Chain certificates, all attempts | Chain certificates, retained attempts | Emitted pass tags | All attempts / tag | Release plan command s, min of 3 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | 9 / 7 | 16,575 | 16,511 | 172 | 96.37 | 85.081 |
| Mold | 22 / 18 | 60,551 | 33,233 | 434 | 139.52 | 219.008 |

The release minima come from run 21p's byte-matched bitmap build. Timed commands used `RAYON_NUM_THREADS=4` under an eight-CPU affinity cap. The scoped measurements below come from one fresh instrumented command per sample. Their seconds sum the scope's exclusive wall time across all whole-level attempts, including searches that produced no pass. In the per-pass columns, counts include zero and assign attempts since the previous committing trial in the retained plan. A commitment that produces multiple posted tags supplies the same search history to each. Winner quantiles use the passes with an observed winner at that stage. Ranks are one-based and include unsuccessful searches since the previous commitment. The whole-level attempt row counts the initial plan and all retries for the same level.

| # | Stage | Bracket count p50 / p95 | Bracket winner p50 / p95 (n) | Bracket s | Mold count p50 / p95 | Mold winner p50 / p95 (n) | Mold s |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | whole-level attempt | 1 / 3 | 1 / 3 (172) | 4.113 | 2 / 3 | 2 / 3 (434) | 18.603 |
| 2 | retry overhead | 0 / 2 | 2 / 2 (12) | 7.830 | 1 / 2 | 1 / 2 (287) | 6.854 |
| 3 | Poisson level | 2 / 6 | 3 / 6 (85) | 0.780 | 3 / 9 | 3 / 9 (349) | 4.731 |
| 4 | front contour | 2 / 6 | 3 / 6 (85) | 0.972 | 3 / 10 | 3 / 9 (349) | 5.145 |
| 5 | wall run/span | 3 / 6 | 2 / 4 (87) | 5.295 | 4 / 9 | 2 / 7 (9) | 5.157 |
| 6 | front pretrim | 0 / 3 | 3 / 4 (66) | 0.009 | 3 / 6 | 3 / 6 (200) | 0.057 |
| 7 | approach trim | 0 / 1027 | 573 / 1819 (75) | 5.364 | 151 / 1505 | 244 / 1263 (300) | 25.373 |
| 8 | ending trim | 0 / 1027 | 553 / 1824 (75) | 5.399 | 143 / 1505 | 255 / 1267 (300) | 26.416 |
| 9 | open approach/ending pair | 0 / 9 | 3 / 41 (75) | 0.402 | 3 / 276 | 4 / 316 (300) | 2.419 |
| 10 | alternate open approach | 0 / 6 | 6 / 25 (11) | 0.551 | 0 / 3 | 2 / 6 (7) | 1.858 |
| 11 | lap seam | 0 / 161 | 83 / 244 (11) | 0.051 | 1 / 388 | 3 / 395 (54) | 1.369 |
| 12 | lap approach | 0 / 1 | 5 / 92 (6) | 0.000 | 0 / 14 | 1 / 10 (20) | 0.004 |
| 13 | wall approach | 1 / 267 | 1 / 39 (38) | 3.114 | 0 / 1 | 1 / 68 (8) | 0.674 |
| 14 | wall ending | 0 / 4 | 1 / 1 (1) | 0.000 | 0 / 0 | 2 / 2 (1) | 0.000 |
| 15 | closed dispatch | 1 / 2 | — | 0.004 | 1 / 3 | 2 / 9 (19) | 7.500 |
| 16 | retessellation | 0 / 2 | 2 / 2 (2) | 0.008 | 1 / 3 | 1 / 4 (60) | 0.042 |
| 17 | wall coalescing | 0 / 0 | — | 0.000 | 0 / 0 | — | 0.000 |
| 18 | chain certificate | 10 / 348 | 9 / 328 (172) | 11.059 | 20 / 279 | 19 / 270 (434) | 72.668 |

## What the trace rules out

For unique, emitted searches with a selected **normal** Poisson level, replacing the baseline choice with the first certified level on the same incoming stock would change 79 of 85 Bracket choices (93%) and 217 of 337 Mold choices (64%). Four Mold pass tags came from selected finishing-level trials. The comparison counts a shared normal-level search once when it supplies several tags. The level-stage p50 rank is three in both samples.

Mold discarded attempts account for 27,318 chain certificates (45.1%). Keeping only its retained attempts still leaves 76.57 chain certificates per tag. Its eager approach and ending trim scouts account for 51.789 scoped seconds, compared with 2.419 exclusive seconds in the pair-selection loop. The chain certificates called by that loop have their own timer row.


## Selection policy at the baseline

| Stage | Selection policy |
| --- | --- |
| Poisson level | The clear-side field gradient predicts the first level. The loop accepts a candidate within 4% of aim early. Otherwise it compares certified peak engagement with the aim and retains the best trial across up to three normal attempts. A final finishing-band attempt is available at the minimum level after a normal ceiling refusal. |
| Poisson contour | Sorts by geometric contour and pose scores, then takes the first candidate with clearance and minimum removal. |
| Wall run and split span | Sorts live runs and then split spans by contour geometry. Each search returns the first run with enough removal. The called wedge inset recovery compares certified candidates by new arrival and residue within its search bank. |
| Open pretrim | Tries the predicted trim first, then the full open front if the trim refuses. |
| Open approach and ending | Builds all straight and curved tangent and roll-off routes at eligible trim stations before trying pairs. It certifies the first acceptable pair in ending-class order. A crossed approach can be replaced by the first alternative that clears the original stock and meets the crossing, wall and clearance checks. |
| Lap seam and wall approach | Seam proximity and frame order rank the basic lap bank. Wall laps also sort seam approaches by a cleared station found with live-stock queries. The first acceptable lap or span wins. Wall recovery leaves an exit at the first cleared candidate in the exit bank. |
| Closed-region call | The first advance with a certified contour wins. Within that advance, the contour with least remaining stock wins. Closed spans first accept a full open span with a cleared departure from the original start. The remaining span bank is compared by certified residue. Closed corner and wedge subsearches have separate certified residue rankings. |
| Retessellation and coalescing | Test the geometrically constructed replacement once, then retain it if its coverage and other acceptance checks hold. |
| Scheduled departure | Attempts the first removal-free transfer that beats the lift time, stepping back through the pass's own cut when needed. |
| Whole-level attempt | Initially plans once, then retries on omitted chords. Retry selection uses posted omission results. A subsequent open-floor retry is conditional on significant omitted cutting and a certified open entry. |

## Ordered pass records

[Bracket passes](bracket-passes.tsv) and [Mold passes](mold-passes.tsv) each contain one row per posted pass tag. Chord bounds identify the tag in the after-path. The `counts` and `winner_ranks` fields use the numeric stage keys in the table. An asterisk marks the candidate carried by the chosen trial. The same route can appear in more than one candidate pair. Each `P` encodes the approach and ending classes. The compressed raw event records retain the station labels, parent spans, timing, and rejected-plan searches. They are under `/tmp/s5-run22t`, along with the scratch release outputs and test receipts.

| Record | Meaning |
| --- | --- |
| `I`, `R` | Initial level plan and subsequent retry, in attempt order |
| `L`, `L+` | Normal or finishing-band Poisson level |
| `Fo`, `Fc` | Open or closed field contour |
| `Wo`, `Wc`, `Ws` | Open or closed wall run or split span |
| `T`, `a…`, `e…` | Front pretrim, approach trim scout or ending trim scout |
| `P…`, `A…` | Joint open approach and ending proof or alternate approach |
| `St`, `Sb`, `Sl`, `Ca` | Tangent or blend wall seam, lap seam, lap approach |
| `Wa…`, `We…` | Wall approach or ending |
| `Cn`, `Cf` | Closed-region next pass or finisher call |
| `X45`, `X25`, `X10`, `Xf`, `Xa`, `Xe` | Closed-region advance, contour, approach or ending inventory event |
| `Za`, `Zc` | Wedge approach or closed corner inventory event |
| `G`, `J`, `Q` | Retessellation, wall coalescing or chord-chain certification |
| `C`, `T`, `R`, `L` after a route code | Cleared, tangent, roll-off or lift |
| `xN` | Repeated adjacent records of the same kind |

A closed-region inventory event is an observation at a protected call site. The probe counts its nested chain certificates. It assigns a selected origin where the retained chain or its exact prefix identifies the proof. The independent post may split or reorder a tagged run, so the trace uses the actual post remap rather than pairing tags by ordinal.


The trace associates all 606 posted tags with a certificate rank. The retained proof at Mold L11 tag 53 has an exact prefix also seen in the discarded attempt. Its rank is inferred by aligning the 543-event closed search sequences, which match in full. Other ranks use the retained certificate and its enclosing candidate scopes. [Trace summarizer](summarize.py)
