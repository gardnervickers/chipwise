# S5 run 40 · Constructed bite steps

**Drop.** The constructed rule cleared 15.864 of the 258.047 mm² that the kernel swept inside the frozen Mold L11 tracker mask. It emitted no bites on Mold L12, where the kernel swept 86.045 mm² inside the frozen scout mask. Both are below half the kernel area. The candidate and instrumentation remain in scratch.

The spike source was 16231d4a, with the 918d15b2 section-dump guard present and untouched. The L11 replay uses the reconstructed Run 39b tracker retirement tape, 417 bordering starts and the original 45,777-cell mask. L12 is an isolated full-level plan with the archived chronological L0–L11 prefix, incoming pose and posted model. Its target is the single 31,802-cell scout component mapped back to world coordinates. The traced search L12 output is byte-identical in canonical path and posting data to the archived 39c whole-schedule output. Both arms use the same stock, certificates, stroke minimums and shape rules.

All builds, targeted tests and native post jobs were serial, with `nice -n 15`, `CARGO_BUILD_JOBS=4`, `cargo -j 4`, `RUST_TEST_THREADS=4`, and one Rayon thread. The sandbox denied the first priority change. That invocation was cancelled and the measurements above use the restarted reduced-priority runs. The cached native posting libraries provided the targeted decoder. No production crate was rebuilt or edited.

## 1 · Current stroke search

A step is one call that requests a first or continuation chord, including provisional stroke branches. “Heading probes” counts nominal heading and step-length pairs. The outcome columns count actual distinct chord tests or no-slide failures. One nominal heading can yield multiple legal-boundary tangents, and some tangents collapse to a duplicate. “Accepted below aim” is a diagnostic subset of the accepted candidates. The search does not reject positive removing load solely for being under the aim. Access is checked before the step search, so there is no step-level access refusal. At the station layer, L12's failed visits report 41 access refusals. The L11 query offered the first successful stay-down route.

| Mold L11 | Step calls | Probes total | Probes p50 / p95 | Accepted candidates | Accepted below aim | No removal | Above start cap / above normal | Climb | Domain | Protected | Duplicate |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| First | 34 | 4,896 | 144 / 144 | 21 | 17 | 4,587 | 6 / 0 | 41 | 117 | 0 | 272 |
| Continuation | 283 | 3,952 | 14 / 14 | 3,032 | 1,442 | 85 | 0 / 68 | 21 | 126 | 0 | 620 |

| Mold L12 | Step calls | Probes total | Probes p50 / p95 | Accepted candidates | Accepted below aim | No removal | Above start cap / above normal | Climb | Domain | Protected | Duplicate |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| First | 1,471 | 211,824 | 144 / 144 | 14,090 | 11,636 | 116,670 | 12,852 / 4,832 | 59,176 | 5,192 | 48 | 954 |
| Continuation | 33,920 | 474,682 | 14 / 14 | 296,166 | 109,170 | 2,786 | 0 / 46,170 | 6,262 | 61,498 | 2 | 61,798 |

The normal ceiling is 50.130296°. The stroke starts aim for 30.382°. Shape steering sets continuation aims between 23.927° and 33.420°. Exact proof happens after the grid search and minimum-length checks on the current path. The work numbers count decrements of the continuous-proof budget, including occupancy checks and sweep inspections. Timing is thread CPU during the proof only.

| Current search | Exact calls passed / budget refused | Passed checks p50 / p95 | Passed CPU p50 / p95, ms | Emitted chords matched to a proof | Emitted checks p50 / p95 | Emitted CPU p50 / p95, ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Mold L11 | 31 / 0 | 27,620 / 132,935 | 0.163 / 0.838 | 20 / 20 | 26,566 / 123,734 | 0.126 / 0.674 |
| Mold L12 | 420 / 72 | 141,547 / 241,836 | 0.520 / 0.869 | 88 / 88 | 107,917 / 222,944 | 0.396 / 0.825 |

The L12 accepted trial proofs used 0.224 CPU s. Its 72 proof-budget refusals each spent 250,000 checks and together used 0.064 CPU s. Proofs on the final ordinary schedule are separate from this bite-step census. [L11 search counters](/private/tmp/s5-run40/l11-search/summary.json) · [L12 search counters](/private/tmp/s5-run40/l12-search/summary.json)

## 2 · Constructed step

The scratch `S5_RUN40_GROWN=1` path constructs a climb tangent from the first circular moment of live grid stock around a free start. A continuing stroke keeps its incoming heading and the existing curvature bound. The cheap estimator measures forward right and left rim engagement from the live grid at the prospective endpoint, with the current cutter disc excluded. The two bracket endpoints and four bisections give six evaluations. The chosen chord gets the same local geometry and stock checks, then the Run 39 continuous proof. A refusal permits one half step at the same heading. A boundary hit can substitute one aligned legal-edge tangent. The trial never scans new headings after a refusal. The whole-stroke minima, nested family, thin-stock check, exact retrace and coalesced-chord proof still apply.

The kernel column uses the frozen kernel's own chronological sweeps. The stroke counts are contiguous floor cutting runs that remove at least one cell in the fixed target mask. The length includes each contributing run's portions outside the mask. Kernel level clocks are archived planner wall times and add context for a different scope. The search and construction CPU columns measure comparable complete targeted processes.

| Target | Method | Target cleared, mm² | Strokes | Cut length total / p50 / max, mm | Bite proof calls / passed | Process CPU s |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| L11 · 402.337 mm² | Search | 8.183 | 1 | 9.186 / 9.186 / 9.186 | 31 / 31 | 0.56 |
| L11 | Constructed | 15.864 | 3 | 19.300 / 5.250 / 9.367 | 266 / 266 | 0.43 |
| L11 | Kernel | 258.047 | 220 | 834.710 / 0.949 / 118.442 | — | 0.991 level wall |
| L12 · 279.510 mm² | Search | 17.956 | 5 | 27.186 / 3.750 / 8.623 | 492 / 420 | 107.15 |
| L12 | Constructed, accepted output | 0.000 | 0 | — | 29,602 / 28,862 provisional | 79.15 |
| L12 | Kernel | 86.045 | 107 | 183.618 / 0.886 / 11.208 | — | 3.449 level wall |

The L11 constructed result uses 1,932 cheap heading estimates, down from 8,848 search probes. Its 209 provisional step proofs used 0.041 CPU s and the 57 stroke proofs used another 0.010 CPU s. It emits 41 cut chords across three multichord strokes with a proof cost of 25,253 / 60,557 checks and 0.127 / 0.376 ms at p50 / p95. The certified peak rose from 47.813° to 49.219°, under the normal ceiling.

L12 used 194,382 cheap estimates versus 686,506 search probes. Its 28,522 provisional step proofs cost 12.285 CPU s including refusals, and the 1,080 whole-stroke proof calls cost another 0.623 CPU s. There were 740 exact step budget refusals, all at 250,000 checks. The planning command's alternate posting attempt revisited the same geometry. Both attempts hit the same unresolved continuous tape proof at (49.122359, 58.365167) and reverted to the scout path. Whole-level reachable residue was 190.767 mm² for the search, 209.153 mm² for the constructed run's fallback, and 122.625 mm² for the kernel. [L11 constructed counters](/private/tmp/s5-run40/l11-grown/summary.json) · [L12 constructed counters](/private/tmp/s5-run40/l12-grown/summary.json)

### Refused constructed steps

Areas are the union of **still-uncleared fixed-mask cells** touched by the failed chord proposals, or by the provisional draft for the stroke-minimum rows. They overlap between causes and are a diagnostic of where the trials reached. They do not estimate additional certifiable removal. A “no removal” chord can intersect the frozen mask even when its experimental prefix has already cut those cells.

| Refusal | L11 count | L11 candidate area, mm² | L12 count | L12 candidate area, mm² |
| --- | ---: | ---: | ---: | ---: |
| Above first-chord cap | 4 | 0.360 | 1,064 | 27.176 |
| Above normal load | 9 | 4.570 | 385 | 24.381 |
| Positive load below aim | 0 | 0 | 0 | 0 |
| Climb | 2 | 2.197 | 26 | 18.035 |
| No legal centre chord | 65 | 4.526 | 4,384 | 30.814 |
| Protected geometry | 0 | 0 | 12 | 0 |
| No removal | 154 | 0 | 4,448 | 25.392 |
| Continuous proof budget | 0 | 0 | 740 | 29.232 |
| Draft below R/2 | 25 | 3.779 | 571 | 24.293 |
| Draft below R²/20 | 0 | 0 | 150 | 22.729 |

Access remains at the station or connector layer. No step was rejected for access. L12 recorded 34 access refusals in failed visits with the constructed arm. The station gate also recorded nested-family refusals (15 L11, 1,256 L12) and thin-strip refusals (4 L11, 18 L12). These are pre-commit station stops with no emitted area. The final L12 tape veto rejects the entire provisional bite schedule, leaving all 279.510 mm² of its fixed target. L11 leaves 386.473 mm². The required half-kernel areas were 129.023 and 43.022 mm². [Fixed masks and area receipts](/private/tmp/s5-run40/target-coverage.json)

### Targeted gates

| Path | Native decoded bite cuts / fed links | Max endpoint error, mm | Domain / protection max deficit, mm | Fed stock hits / outside posted envelope | Single-chord bites |
| --- | ---: | ---: | ---: | ---: | ---: |
| L11 search | 20 / 26 | 0.000058092 | 0 / 0 | 0 / 0 | 0 |
| L11 constructed | 41 / 59 | 0.000063514 | 0 / 0 | 0 / 0 | 0 |
| L12 search | 88 / 132 | 0.000066031 cut footprint change | 0.000033427 / 0.000033427 | 0 / 0 | 0 |
| L12 constructed | 0 / 0 | — | — | — | 0 |

L11 was posted and decoded with the pinned libraries. The audit used raw NC decimals, rational geometry and true-radius chronological stock. Of the 59 constructed fed legs, 56 repeat an earlier swept centre chord or subset. The other three were checked against the continuous swept-capsule union. L12 search reuses the validated strict receipt on the byte-identical path. Its existing one protected rounding fringe remains within the 0.0001 mm shared envelope. L12 constructed has no posted bite motion to audit after the veto. The independent exact planar replay of both L12 outputs reports 0 mm wrong-direction and 0 mm above normal. All emitted bite chords passed the continuous climb and engagement proof. [L11 decoded audit](/private/tmp/s5-run40/l11-grown/strict.json) · [L12 search bite receipt](/private/tmp/s5-run39/39c/strict/mold/bite-cuts/mold-12.json) · [L12 independent replays](/private/tmp/s5-run40/independent.log)

## Scope and Box verification

Only this report and `steps40.DONE` are worktree additions. The instrumentation, constructed-step opt-in and test harness are under `/private/tmp/s5-run40/`. Default and production source are byte-identical to the starting tree. The added scratch planner logic has zero fixture-literal matches. No commit was made.

The Mac ran neither the three-sample check nor the 64-variant matrix or whole parity. For a future candidate on the Box, run all 64 coupons first and compare flags-off canonical paths and decoded source coverage, then run pinned production camcheck and independent replay on Bracket, Mold and Manifold. Check exact default parity on all 37 levels and strict decoded stock, domain and protection against the shared posted tolerance. Track the inherited t and u rotate coupon omissions separately. This scratch candidate already meets the drop rule.
