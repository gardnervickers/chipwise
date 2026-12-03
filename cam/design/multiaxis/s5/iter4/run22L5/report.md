# S5 run 22L5

Wall distance cleared coupon l in **3 tagged passes** with 100% reachable coverage and zero final slivers. Poisson used 34 and harmonic used 24. The six-pass gate passed, so the run continued through nearest-neighbour leftovers, mirror start selection, and the full Wall matrix. The final l variants used 3–4 passes with zero final slivers.

The frozen comparison used `76885bd9`. The nearest-neighbour checkpoint was `a1a4c950`, and the full Wall matrix used `4643125a`. Enable the tracker with `S5_LEVEL_TRACK=1`. `S5_LEVEL_FAMILY=poisson|wall|harmonic` selects the field and defaults to Poisson. The measurement runs explicitly enabled `S5_LEVEL_BRIDGES=1`. Setting it to `0` disables the tracked and leftover bridge offers.

## Frozen three-arm comparison

The same tracker bisected the level, applied no-sliver lookahead, and certified each accepted chord against the intrinsic section and chronological scheduled stock where present. All arms retained boundary continuation, the admitted-floor clearance bound, and the bridge policy. Wall uses the analytic distance to the dumped cutter offsets. A clear start on an offset enters the first loaded arc in the climb direction, and a clear chord back on that offset ends the arc after the bridge search. A component without an incident physical wall uses Poisson. Harmonic uses zero source, zero on the cleared bank and one at physical walls. The computational domain edge has zero flux in the harmonic stencil. The maximum principle for the converged weighted stencil limits interior extrema. Saddle geometry and uneven spacing can still fragment an iso-curve where the band is asymmetric. On b wall-plus, harmonic spent about 50 seconds per command repeat and ended 15 tracker attempts at the march budget. The solve took about one millisecond in the first repeat. Most of the computation happened after field selection.

The ledger covers all 108 arm and case combinations. All 96 coupon runs reached 100% reachable coverage, zero final slivers and zero wall length over tolerance. The frozen Bracket L5 replay also met all three stock gates with Poisson and Harmonic. Harmonic used 18 tagged passes there, compared with 25 for Poisson. Coverage, final slivers, cleanup and wall excess come from independent replay. Wall length is the portion above tolerance, and max excess is the largest measured excess. “Light” is the evaluator's share of cut length under half the aim. The pass ledger also gives tracker-only light length using the accepted chord's certified peak. “Nominal over” is the share of sampled tracker cut length above `1.10 × aim`, using the first geometrically admissible chord offer before its local lowering and a live-stock midpoint estimate. A lead, departure or bridge restart uses its accepted peak. The sampled share and raw lengths are in the ledger. Lowerings count recorded local drop offers that became accepted chords. Boundary continuation chords have their own count. The ledger includes coarse load samples, chord certificate attempts and the ratio of certificates to emitted tracker cut chords. A blank share means the tracker emitted no sampled cut length. Exact-stop times use the production post for samples and the axis-wise block model for coupons. Non-cut time sums fed links and rapid moves. Entry time is separate in the CSV. Plan time is the minimum of three four-worker runs at the reported level. [All measurements](metrics.csv) · [Per-attempt ends, lowering causes and load](pass-ends.csv)

| Case | Field | Passes | Coverage % | Slivers / mm² | Cleanup | Wall length / max excess mm | Light / nominal over % | Lowerings | Exact cut / non-cut s | Blended cut / non-cut s | Plan s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| a | A Poisson | 4 | 100.000 | 0 / 0.000 | 0 | 0.00 / 0.000 | 10.4 / 0.0 | 104 | 13.62 / 8.99 | 5.47 / 3.56 | 0.102 |
| a | B Wall | 4 | 100.000 | 0 / 0.000 | 0 | 0.00 / 0.000 | 8.3 / 0.0 | 0 | 13.03 / 2.70 | 5.28 / 1.88 | 0.089 |
| a | C Harmonic | 4 | 100.000 | 0 / 0.000 | 0 | 0.00 / 0.000 | 10.4 / 0.0 | 104 | 13.62 / 8.99 | 5.47 / 3.56 | 0.104 |
| b | A Poisson | 13 | 100.000 | 0 / 0.000 | 0 | 0.00 / 0.070 | 21.7 / 0.0 | 16 | 103.24 / 40.30 | 28.43 / 11.46 | 0.476 |
| b | B Wall | 22 | 100.000 | 0 / 0.000 | 0 | 0.00 / 0.070 | 15.4 / 0.1 | 4 | 73.04 / 17.06 | 24.34 / 9.70 | 0.478 |
| b | C Harmonic | 9 | 100.000 | 0 / 0.000 | 0 | 0.00 / 0.070 | 14.4 / 0.1 | 23 | 97.32 / 18.22 | 26.52 / 5.62 | 0.425 |
| l | A Poisson | 34 | 100.000 | 0 / 0.000 | 0 | 0.00 / 0.070 | 44.5 / 2.1 | 1186 | 57.30 / 83.49 | 18.18 / 29.99 | 0.624 |
| l | B Wall | 3 | 100.000 | 0 / 0.000 | 0 | 0.00 / 0.070 | 11.8 / 0.0 | 0 | 26.70 / 1.07 | 6.77 / 0.72 | 0.169 |
| l | C Harmonic | 24 | 100.000 | 0 / 0.000 | 0 | 0.00 / 0.070 | 37.3 / 1.6 | 1301 | 44.82 / 75.16 | 14.58 / 25.05 | 0.520 |
| n | A Poisson | 16 | 100.000 | 0 / 0.000 | 0 | 0.00 / 0.000 | 41.1 / 0.2 | 329 | 99.62 / 68.17 | 33.38 / 25.26 | 0.845 |
| n | B Wall | 12 | 100.000 | 0 / 0.000 | 0 | 0.00 / 0.000 | 28.1 / 0.2 | 4 | 83.82 / 23.91 | 29.19 / 11.09 | 2.963 |
| n | C Harmonic | 17 | 100.000 | 0 / 0.000 | 0 | 0.00 / 0.000 | 41.2 / 0.2 | 320 | 99.72 / 73.57 | 33.20 / 26.32 | 0.870 |
| Bracket L0 | A Poisson | 36 | 99.069 | 6 / 1.635 | 0 | 17.00 / 1.336 | 63.3 / 0.0 | 2542 | 319.99 / 22.38 | 118.76 / 18.27 | 5.012 |
| Bracket L0 | B Wall | 33 | 99.313 | 0 / 0.000 | 0 | 0.81 / 1.430 | 10.2 / 0.5 | 16 | 53.05 / 31.81 | 41.57 / 25.34 | 1.545 |
| Bracket L0 | C Harmonic | 30 | 99.089 | 5 / 0.993 | 0 | 14.48 / 1.336 | 63.1 / 0.0 | 1030 | 318.48 / 18.56 | 118.26 / 15.77 | 4.806 |
| Bracket L3 | A Poisson | 20 | 99.900 | 18 / 1.494 | 1 | 7.32 / 0.633 | 44.4 / 0.2 | 1022 | 72.59 / 17.87 | 33.31 / 17.43 | 1.327 |
| Bracket L3 | B Wall | 15 | 98.510 | 2 / 22.263 | 2 | 79.96 / 0.352 | 21.4 / 4.0 | 60 | 30.93 / 14.77 | 23.70 / 13.86 | 4.392 |
| Bracket L3 | C Harmonic | 20 | 99.943 | 4 / 0.853 | 0 | 3.05 / 0.633 | 45.0 / 0.2 | 974 | 75.44 / 17.58 | 33.79 / 17.08 | 1.319 |
| Bracket L5 | A Poisson | 25 | 100.000 | 0 / 0.000 | 0 | 0.00 / 0.000 | 71.9 / 0.3 | 1709 | 82.08 / 22.54 | 35.37 / 22.22 | 1.679 |
| Bracket L5 | B Wall | 13 | 96.695 | 1 / 22.518 | 2 | 80.00 / 0.352 | 61.5 / 0.9 | 59 | 30.36 / 13.19 | 22.53 / 11.24 | 0.900 |
| Bracket L5 | C Harmonic | 18 | 100.000 | 0 / 0.000 | 0 | 0.00 / 0.000 | 71.5 / 0.2 | 367 | 80.12 / 16.41 | 34.70 / 15.69 | 1.388 |
| Mold L11 | A Poisson | 114 | 88.037 | 85 / 56.224 | 2 | 165.18 / 26.742 | 38.4 / 0.5 | 1366 | 391.46 / 71.80 | 118.67 / 72.68 | 7.485 |
| Mold L11 | B Wall | 143 | 38.220 | 27 / 54.712 | 0 | 284.34 / 54.867 | 51.5 / 4.3 | 141 | 125.07 / 74.88 | 39.70 / 80.84 | 5.861 |
| Mold L11 | C Harmonic | 118 | 87.456 | 64 / 55.143 | 1 | 167.40 / 25.711 | 38.2 / 0.5 | 1772 | 387.06 / 73.76 | 117.95 / 75.15 | 29.905 |

### Tagged passes on all coupon variants

| Coupon | Field | base | rotate | shift | mirror | double | wall-plus | wall-minus | dump |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| a | A Poisson | 4 | 4 | 4 | 4 | 4 | 4 | 4 | 4 |
| a | B Wall | 4 | 4 | 4 | 4 | 4 | 4 | 4 | 4 |
| a | C Harmonic | 4 | 4 | 4 | 4 | 4 | 4 | 4 | 4 |
| b | A Poisson | 13 | 13 | 13 | 10 | 13 | 10 | 9 | 9 |
| b | B Wall | 22 | 22 | 22 | 22 | 22 | 22 | 20 | 20 |
| b | C Harmonic | 9 | 9 | 9 | 13 | 9 | 39 | 10 | 8 |
| l | A Poisson | 34 | 34 | 34 | 50 | 34 | 26 | 20 | 51 |
| l | B Wall | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 4 |
| l | C Harmonic | 24 | 24 | 24 | 52 | 24 | 53 | 30 | 32 |
| n | A Poisson | 16 | 16 | 16 | 17 | 16 | 16 | 18 | 18 |
| n | B Wall | 12 | 12 | 12 | 12 | 12 | 12 | 11 | 9 |
| n | C Harmonic | 17 | 17 | 17 | 17 | 17 | 16 | 18 | 17 |

### Pass endings on l and Mold L11

| Case | Field | Tracker attempts by end | Bite passes by end | Open wall departures |
| --- | --- | --- | --- | --- |
| l | A Poisson | lap (2), march budget (9), no exterior start (1), no forward chord in band (12), open stock edge (6) | no_removal (1) | cleared (2), lift (1) |
| l | B Wall | cleared bank (2) | — | — |
| l | C Harmonic | lap (1), march budget (2), no forward chord in band (11), open stock edge (5), stepper chord leaves the centre domain or protected clearance (1) | load (1) | cleared (2), lift (1) |
| Mold L11 | A Poisson | clear contour loop (1), lap (1), no exterior start (49), no forward chord in band (20), open stock edge (26), stepper scheduled certificate found left-side load (4) | no_removal (36) | cleared (1), lift (2) |
| Mold L11 | B Wall | cleared bank (75), march budget (4), no forward chord in band (6), open stock edge (12), stepper scheduled certificate found left-side load (3) | no_removal (2), scheduled_load (5), target (3) | — |
| Mold L11 | C Harmonic | clear contour loop (1), lap (1), march budget (1), no exterior start (47), no forward chord in band (20), open stock edge (26), stepper scheduled certificate found left-side load (2) | no_removal (37) | cleared (1), lift (2) |

- Poisson [l](poisson-l.png) · [Mold L11](poisson-mold-l11.png)
- Wall [l](wall-l.png) · [Mold L11](wall-mold-l11.png)
- Harmonic [l](harmonic-l.png) · [Mold L11](harmonic-mold-l11.png)

## Geometric selection proposal

Wall distance reduced tagged passes on every l and n variant. Poisson tied Wall on a and avoided the extra wall-offset arcs on b. Wall still reduced exact-stop cut plus non-cut time against Poisson on all 32 coupons, including b. The proposed geometry rule prioritizes pass count when those outcomes diverge. Use an explicit production selector while validating the rule against live scheduled stock.

For a wall paired to a cleared bank, measure the normal width `w(s)` from the wall to that bank. Let `h = min(stepover, R × (1 − cos(aim)))` be one nominal radial advance. Prefer Wall when `min(w) < h < max(w)`. The two margins are continuous geometric quantities. A positive margin on both sides means the thin face can finish in one pass while the thick side still needs another lane. Prefer Poisson where the width stays on one side of `h` or where a pair of wall and clear bank cannot be resolved. This is a planning choice. Intrinsic-chart legality, the same declared band and chronological stock certificates remain the correctness gates for either field. Wall-free regions can continue with Poisson.

The initial coupon diagnostic intersects the wall normals with the cutter-radius expansion of the blank, clips to the legal centre domain, and normalizes by `h`. Each tested variant of l and n straddled one advance. Each tested variant of a and b stayed above it. The result below uses the frozen plan for the family selected by that geometry. The width rule was evaluated on coupon inputs. It remains a proposal for changing families per live production region. [Width evidence](band-widths.csv) · [Width probe](band_widths.py)

| Coupon | Min width / h across variants | Max width / h across variants | Proposed | Tagged pass range | Variants at 100% / 0 slivers / 0 wall length |
| --- | --- | --- | --- | --- | --- |
| a | 3.888–3.889 | 3.888–3.889 | A Poisson | 4–4 | 8 |
| b | 2.222–2.223 | 9.123–9.124 | A Poisson | 9–13 | 8 |
| l | 0.555–0.556 | 3.888–3.890 | B Wall | 3–4 | 8 |
| n | 0.922–0.923 | 6.569–6.589 | B Wall | 9–12 | 8 |

## Follow-through on the Wall candidate

The leftover handoff now considers one nearest pending stretch from the last cutter pose at a time. The geometric start ranking keeps certified approach and travel priority, then resolves equivalent candidates by extrema along the undirected intrinsic axes and by lead distance. Existing climb direction and entry certification still determine whether a candidate is admissible. The prototype ranked extrema ahead of travel and raised b's base pass count from 22 to 34. The final rule preserves travel priority.

| Coupon | Checkpoint | Passes | Exact non-cut s | Blended non-cut s | Leftover handoffs |
| --- | --- | --- | --- | --- | --- |
| l | Measured | 3 | 1.07 | 0.72 | 0 |
| l | Nearest-neighbour | 3 | 1.07 | 0.72 | 0 |
| l | After mirror start | 3 | 1.07 | 0.72 | 0 |
| n | Measured | 12 | 23.91 | 11.09 | 0 |
| n | Nearest-neighbour | 12 | 23.91 | 11.09 | 0 |
| n | After mirror start | 12 | 23.91 | 11.09 | 0 |

The final full matrix used the explicit Wall selector. A separate Poisson replay on the same source covered a and b, the complete Bracket schedule and Mold L11 to measure the proposed fallback. The coupon gate column requires 100% reachable coverage, zero final slivers and zero wall length over tolerance. [Final Wall measurements](acceptance/metrics.csv) · [Final Wall pass endings](acceptance/pass-ends.csv) · [Final Poisson measurements](acceptance-poisson/metrics.csv) · [Final Poisson pass endings](acceptance-poisson/pass-ends.csv)

| Coupon | base | rotate | shift | mirror | double | wall-plus | wall-minus | dump | Coupon gates passed |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| a | 4 | 4 | 4 | 4 | 4 | 4 | 4 | 4 | 8 |
| b | 21 | 21 | 21 | 22 | 21 | 21 | 21 | 23 | 8 |
| l | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 4 | 8 |
| n | 12 | 12 | 12 | 12 | 12 | 12 | 11 | 9 | 8 |

| Case | Field | Passes | Coverage % | Slivers / mm² | Cleanup | Wall length / max excess mm | Light / nominal over % | Lowerings | Exact cut / non-cut s | Blended cut / non-cut s | Plan s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket L0 | Wall | 33 | 99.313 | 0 / 0.000 | 0 | 0.81 / 1.430 | 10.2 / 0.5 | 16 | 53.05 / 31.81 | 41.57 / 25.34 | 1.577 |
| Bracket L0 | Poisson | 34 | 99.069 | 6 / 1.635 | 0 | 17.00 / 1.336 | 63.3 / 0.0 | 2542 | 319.67 / 20.88 | 118.65 / 17.09 | 5.095 |
| Bracket L1 | Wall | 37 | 99.258 | 9 / 1.134 | 0 | 6.19 / 1.523 | 10.6 / 0.4 | 12 | 53.62 / 41.59 | 41.57 / 41.62 | 1.606 |
| Bracket L1 | Poisson | 30 | 99.148 | 3 / 1.626 | 0 | 17.57 / 1.242 | 63.1 / 0.0 | 828 | 315.56 / 20.59 | 116.94 / 16.57 | 4.387 |
| Bracket L2 | Wall | 40 | 98.677 | 0 / 0.000 | 0 | 0.37 / 1.336 | 55.2 / 0.5 | 20 | 56.65 / 42.51 | 43.07 / 42.34 | 2.232 |
| Bracket L2 | Poisson | 47 | 98.610 | 0 / 0.000 | 0 | 0.37 / 1.148 | 80.1 / 0.0 | 1030 | 290.17 / 25.64 | 107.75 / 21.49 | 4.464 |
| Bracket L3 | Wall | 15 | 98.510 | 2 / 22.263 | 2 | 79.96 / 0.352 | 21.4 / 4.0 | 60 | 30.93 / 14.69 | 23.70 / 13.86 | 4.471 |
| Bracket L3 | Poisson | 20 | 99.900 | 18 / 1.494 | 1 | 7.32 / 0.633 | 44.4 / 0.2 | 1022 | 72.59 / 18.25 | 33.31 / 17.43 | 1.365 |
| Bracket L4 | Wall | 15 | 98.511 | 2 / 22.254 | 2 | 79.88 / 0.352 | 22.0 / 4.0 | 60 | 31.49 / 18.18 | 23.80 / 16.62 | 4.569 |
| Bracket L4 | Poisson | 21 | 99.904 | 16 / 1.441 | 1 | 7.53 / 0.586 | 43.7 / 0.3 | 456 | 80.63 / 19.11 | 34.93 / 18.47 | 1.365 |
| Bracket L5 | Wall | 12 | 96.695 | 1 / 22.518 | 1 | 80.00 / 0.352 | 60.8 / 0.9 | 59 | 29.57 / 12.52 | 22.34 / 10.92 | 0.851 |
| Bracket L5 | Poisson | 25 | 100.000 | 0 / 0.000 | 0 | 0.00 / 0.000 | 71.9 / 0.3 | 1709 | 82.08 / 22.28 | 35.37 / 22.24 | 1.733 |
| Bracket L6 | Wall | 37 | 99.009 | 13 / 7.093 | 24 | 36.95 / 0.539 | 32.0 / 0.0 | 1 | 25.21 / 25.58 | 13.33 / 19.16 | 1.218 |
| Bracket L6 | Poisson | 6 | 99.945 | 5 / 0.396 | 1 | 2.80 / 0.305 | 5.7 / 0.0 | 5 | 35.44 / 4.69 | 18.10 / 3.73 | 0.756 |
| Mold L11 | Wall | 191 | 64.610 | 48 / 55.002 | 1 | 262.41 / 40.430 | 46.4 / 4.3 | 176 | 208.57 / 93.84 | 63.12 / 94.23 | 8.020 |
| Mold L11 | Poisson | 94 | 87.592 | 68 / 59.414 | 0 | 181.13 / 25.711 | 37.1 / 0.5 | 1328 | 380.62 / 65.80 | 115.63 / 70.07 | 7.299 |

Both complete Bracket sequences passed `s5_after_camcheck` for L0–L6, with zero omitted cut or entry chords, entry violations, wrong-direction contact, engaged fed links and rapid collisions. The independent stock gate at L5 distinguishes the arms. Poisson achieved 100% reachable coverage, zero final slivers and zero wall length over tolerance. Wall reached 96.695%, left one sliver and left 80.000 mm of wall over tolerance. The Wall planner recorded a 30.023 mm² uncut-stock gap at L5. The frozen Wall schedule already showed that gap, and L5 started from each arm's own prior stock history.

Mold L11 Wall used 37 tracker-to-bite handoffs, within the target of 59, while independently covering 64.610% of reachable stock. Final Poisson used 30 handoffs and covered 87.592%. The Mold camcheck wrote a receipt and exited 101 on the L11 prefix. It requires suffix levels and source ramps, and also reported missing horizontal cutting at L4, L5, L7, L8 and L10. The L11 receipts reported zero omitted cut or entry chords, entry violations, wrong-direction cutting, engaged fed links and rapid collisions. Those receipts establish the posted-motion checks for L11 while the stock replay shows the outstanding cutting deficit.

The final Wall n base used 12 passes with 83.82 s exact-stop cutting and 23.91 s exact-stop non-cut, within all three 22L3 reference figures. The final Wall l and n mirrors matched the base pass-family histograms and changed lateral cut length by 0.275 and 0.101 mm respectively. The double twins matched the same histograms, with normalized lengths equal to the reported precision. The b mirror still differs in pass families and length under both fields. Its independent coupon stock gates passed. All 32 coupons selected by the proposed rule passed the coverage, sliver and wall gates on the final source.

## Reproduction

Use `nix develop ~/src/github.com/gardnervickers/chipwise -c` with `CARGO_BUILD_JOBS=8`, `RUST_TEST_THREADS=8` and `RAYON_NUM_THREADS=4`. Build the respective checkpoint with `cargo build --release --offline -j 8 --manifest-path cam/spikes/s5-front/Cargo.toml`. Run `measure.py measure --binary <frozen-s5> --scratch <fresh-scratch>` for the 108-row comparison. Run with `--full-bracket --arm wall` for the 40-row Wall follow-through, or with the Poisson arm and the sample and a/b case keys for the Poisson follow-through. Run `band_widths.py /tmp/s5-run22s2/final/inputs` for the geometry ledger. The replay driver uses the frozen input archive and production camcheck fixture shown by `--help`. Ten focused wavefront tests passed and one fixture was ignored. [Replay driver](measure.py)
