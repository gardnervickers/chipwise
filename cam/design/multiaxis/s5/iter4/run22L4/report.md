# S5 run 22L4

**DROP.** Coupon l used 31 tagged passes with boundary continuation and 34 after adding fed bridges. The gate was six. Boundary continuation reduced the number of geometry endings, but nine of l's tracker attempts still hit the march budget after the bridge change. The run stopped after Step 3, before nearest-neighbour ordering, mirror start selection, and the full acceptance matrix.

| Checkpoint | Commit | Result |
| --- | --- | --- |
| Bisected selector restored | `1826e565` | Reapplied `62cd14d9` |
| Step 1 | `62971474` | Boundary continuation, 31 tagged passes on l |
| Step 2 | `5e8fa2b1` | First admitted floor lane bracketed above a clearance-derived floor |
| Step 3 | `cbe38a1d` | Fed bridges, 34 tagged passes on l |

## Boundary continuation and pass ends

When the projected chord and existing lower-level offers fail, the tracker tries an incident domain edge or a shorter forward chord in the same band. It certifies the full chord for domain and protected clearance, then checks section and scheduled stock as for a normal chord. It attempts to return to the chosen level after a boundary chord and retains the skipped stretch for the existing leftover and residue handling.

The band search tests a finite set of lengths and headings and checks field membership at five stations. The end label “no forward chord in band” records exhaustion of those offers. The march budget bounds traces that keep finding offers without closing or leaving the contour. The final replay checks whether reachable stock was left behind. The planner retains boundary skips and uses its existing gap classifier for unreachable residue. The run did not establish that every skipped stretch was reachable on the very next pass. l had zero reachable residue and zero final slivers in both replays.

## Bracket L5

The archived bisected run selected level 0.01507 with a sampled peak of 86.5°. The tangent approach emitted ten cut chords before scheduled load stopped it. It removed no section stock and never joined the lane. Production replay credited 8.19 mm² of stock removal above or outside the independent evaluator's reachable target. All 50 subsequent bite approaches were inaccessible. The initial open-floor retry was discarded.

With Step 1, the existing open-floor retry was accepted and selected 0.12135 at 46°. Step 2 bounded the first bracket from below at 0.02781, derived from the field gradient and aim advance at the cleared bank. It selected 0.11622 at 45° and completed a lap. Independent Step 2 replay measured 100% coverage, zero final slivers, and zero wall length over tolerance. The earlier levels changed the stock entering L5, so the experiments do not isolate the original low bracket from the scheduled-stock changes. The floor bound keeps the first admitted-floor bracket above the cleared approach.

## Bridge rule

A bridge follows the same level or uses a straight clear connector to a forward station on it. The restart must remove stock and pass the chronological climb and load checks. The connector is offered at floor depth only when the intrinsic section and, when present, scheduled stock both certify it clear. The cap is four diameters. The same estimate applies when a leftover approach can stay down. Timing compares fed blocks with a nominal safe-Z lift, rapid and feed re-entry using exact stops. For scheduled runs the estimate uses the operation feeds. For coupons the estimate uses fixed intrinsic units. Bridge receipts record planner choices. Scheduled link certification can re-route them before posting.

## Pass-end table

These counts cover tracker attempts. A failed start appears in the final column. Tagged passes also include wall passes and bites. The archived geometry bucket includes both clearance and projection failures. [Per-attempt trace](pass-ends.csv)

| Case | Stage | Tags | Geometry | Forward offers exhausted | Open edge | Lap | Clear loop | Budget | Load or direction | No start |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| l | Base | 31 | 23 | 0 | 2 | 1 | 0 | 0 | 0 | 0 |
| n | Base | 16 | 5 | 0 | 4 | 1 | 0 | 0 | 0 | 0 |
| Bracket L0 | Base | 35 | 11 | 0 | 2 | 10 | 0 | 0 | 0 | 4 |
| Bracket L5 | Base | 1 | 0 | 0 | 0 | 0 | 0 | 0 | 1 | 0 |
| Mold L11 | Base | 108 | 25 | 0 | 26 | 1 | 0 | 0 | 0 | 44 |
| l | Step 1 | 31 | 0 | 11 | 3 | 1 | 1 | 9 | 1 | 0 |
| n | Step 1 | 16 | 0 | 3 | 5 | 1 | 0 | 1 | 0 | 0 |
| Bracket L0 | Step 1 | 36 | 0 | 7 | 2 | 10 | 2 | 2 | 0 | 4 |
| Bracket L5 | Step 1 | 19 | 0 | 2 | 6 | 1 | 1 | 0 | 0 | 0 |
| Mold L11 | Step 1 | 112 | 0 | 21 | 26 | 1 | 1 | 0 | 3 | 49 |
| Bracket L5 | Step 2 | 25 | 0 | 3 | 4 | 1 | 0 | 5 | 0 | 0 |
| l | Step 3 | 34 | 0 | 12 | 6 | 2 | 0 | 9 | 0 | 1 |
| n | Step 3 | 16 | 0 | 3 | 5 | 1 | 0 | 1 | 0 | 0 |
| Bracket L0 | Step 3 | 36 | 0 | 7 | 2 | 10 | 2 | 2 | 0 | 4 |
| Bracket L5 | Step 3 | 25 | 0 | 3 | 4 | 1 | 0 | 5 | 0 | 0 |
| Mold L11 | Step 3 | 114 | 0 | 20 | 26 | 1 | 1 | 0 | 4 | 49 |

## Bridge and lift evidence

Lengths are in tool diameters. Feed seconds sum the accepted offers in the planner's timing model. A floor departure is an upward crossing out of the floor plane, including the final departure. The three lift columns give the bisected base, the immediate pre-bridge schedule, and the bridge candidate. Rejections count candidate offers. A failed search can contribute multiple clearance refusals and one no-continuation event. [Accepted bridges](bridges.csv) · [Refusals by cause](bridge-refusals.csv)

| Case | Tracker bridges | Leftover bridges | Length min / median / max | Fed s | Lifts base / pre-bridge / bridge |
| --- | --- | --- | --- | --- | --- |
| l | 3 | 0 | 0.061 / 0.064 / 0.107 | 0.164 | 19 / 19 / 23 |
| n | 7 | 0 | 0.062 / 0.187 / 1.500 | 2.551 | 10 / 10 / 10 |
| Bracket L0 | 3 | 0 | 0.054 / 0.056 / 0.057 | 0.142 | 22 / 25 / 25 |
| Bracket L5 | 1 | 0 | 0.123 / 0.123 / 0.123 | 0.107 | 1 / 17 / 17 |
| Mold L11 | 8 | 0 | 0.054 / 0.115 / 0.235 | 0.863 | 76 / 80 / 83 |

| Case | Bridge search | Refused offers by cause |
| --- | --- | --- |
| l | tracker | domain clearance (105), no forward removing continuation (37), stock clearance (86) |
| l | leftover | domain clearance (53), stock clearance (14) |
| n | tracker | domain clearance (1), length cap (3), lift faster (1), no forward removing continuation (22), section direction (1), stock clearance (3) |
| Bracket L0 | tracker | domain clearance (136), no forward removing continuation (25), stock clearance (433) |
| Bracket L5 | tracker | domain clearance (2), no forward removing continuation (18) |
| Mold L11 | tracker | domain clearance (54), no forward removing continuation (104), stock clearance (51) |
| Mold L11 | leftover | stock clearance (35) |

All three accepted bridges on l were shorter than 0.11 diameters. Its floor departures rose from 19 to 23 and its exact-stop non-cut time rose from 74.85 s to 83.49 s. The short bridges left the dominant fragmentation in place. The production exact-stop times at Bracket L0 and L5 were unchanged from their pre-bridge runs even though the planner accepted bridge offers there.

## Coverage and timing

Coverage, final slivers, cleanup and wall excess are from independent stock replay. Wall length counts the part of the wall beyond tolerance. Plan time is the minimum of three runs configured with four Rayon workers. Exact-stop time uses the production post for the sample prefixes and the axis-wise block model for coupons. Non-cut time sums fed links and travel. [Measurement ledger](metrics.csv)

| Case | Stage | Coverage % | Slivers / mm² | Cleanup | Wall length mm | Max wall excess mm | Plan s | Exact-stop cut / non-cut s | Blended cut / non-cut s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| l | Base | 100.000 | 0 / 0.000 | 0 | 0.00 | 0.070 | 0.713 | 60.42 / 68.56 | 17.20 / 25.88 |
| n | Base | 100.000 | 0 / 0.000 | 0 | 0.00 | 0.000 | 1.011 | 98.91 / 28.02 | 33.21 / 12.90 |
| Bracket L0 | Base | 99.069 | 6 / 1.635 | 0 | 17.00 | 1.336 | 6.292 | 319.93 / 19.59 | 118.73 / 15.70 |
| Bracket L5 | Base | 0.000 | 0 / 0.000 | 0 | 80.00 | 9.633 | 1.944 | 0.13 / 1.73 | 0.11 / 0.38 |
| Mold L11 | Base | 87.486 | 81 / 56.101 | 2 | 172.58 | 26.742 | 9.594 | 388.62 / 71.28 | 118.08 / 72.18 |
| l | Step 1 | 100.000 | 0 / 0.000 | 0 | 0.00 | 0.070 | 0.585 | 60.28 / 74.85 | 17.15 / 28.10 |
| n | Step 1 | 100.000 | 0 / 0.000 | 0 | 0.00 | 0.000 | 0.816 | 98.94 / 37.43 | 33.20 / 16.56 |
| Bracket L0 | Step 1 | 99.069 | 6 / 1.635 | 0 | 17.00 | 1.336 | 4.930 | 319.99 / 22.38 | 118.76 / 18.27 |
| Bracket L5 | Step 1 | 100.000 | 0 / 0.000 | 0 | 0.00 | 0.000 | 1.610 | 82.33 / 15.88 | 34.95 / 15.61 |
| Mold L11 | Step 1 | 88.037 | 85 / 56.224 | 2 | 165.18 | 26.742 | 7.727 | 391.27 / 71.06 | 118.57 / 72.04 |
| Bracket L5 | Step 2 | 100.000 | 0 / 0.000 | 0 | 0.00 | 0.000 | 1.822 | 82.08 / 22.54 | 35.37 / 22.22 |
| l | Step 3 | 100.000 | 0 / 0.000 | 0 | 0.00 | 0.070 | 0.681 | 57.30 / 83.49 | 18.18 / 29.99 |
| n | Step 3 | 100.000 | 0 / 0.000 | 0 | 0.00 | 0.000 | 0.890 | 99.62 / 68.17 | 33.38 / 25.26 |
| Bracket L0 | Step 3 | 99.069 | 6 / 1.635 | 0 | 17.00 | 1.336 | 5.326 | 319.99 / 22.38 | 118.76 / 18.27 |
| Bracket L5 | Step 3 | 100.000 | 0 / 0.000 | 0 | 0.00 | 0.000 | 1.795 | 82.08 / 22.54 | 35.37 / 22.22 |
| Mold L11 | Step 3 | 88.037 | 85 / 56.224 | 2 | 165.18 | 26.742 | 7.953 | 391.46 / 71.80 | 118.67 / 72.68 |

## Gate results

| Gate | Step 3 | Limit | Result |
| --- | --- | --- | --- |
| l tagged passes | 34 | ≤ 6 | Fail |
| L5 coverage and final slivers | 100.000% / 0 | 100% / 0 | Pass |
| n passes and exact-stop cut / non-cut | 16 / 99.62 / 68.17 | 16 / 98.9 / 28.0 | Fail |
| Mold L11 handoffs | 64 | ≤ 59 | Fail |

Ten focused wavefront tests passed and one fixture was ignored. Both production prefix receipts reported zero omitted cut or entry chords, wrong-direction contact, engaged fed links, and entry violations. The Bracket harness exited 101 because the L5 prefix omitted L6. The Mold harness exited 101 on missing suffix levels and missing horizontal cutting at L4, L5, L7, L8 and L10. The full Bracket L0–L6 production acceptance run and the coupon variant matrix were skipped at DROP.

[l machinist view](l.png) · [Bracket L0 machinist view](bracket-l0.png)

## Reproduction

Build the checkpoint in the Chipwise Nix shell with `CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8` and `cargo build --release --offline -j 8 --manifest-path cam/spikes/s5-front/Cargo.toml`. Use the measurement driver with `measure --stage all --case l-asymmetric-skin/base --case n-short-side-band/base --case bracket-l5 --case mold-l11`, the frozen binary, and a fresh scratch directory. The driver enables level tracking and four Rayon workers. For L0, replay the L0 plan from the L5 prefix against the L0 dump, the prefix production receipt, and the summary with the 0.30 mm radial allowance. [Measurement driver](../run22L/measure.py)
