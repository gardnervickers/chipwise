# S5 run 22L3

**DROP.** Coupon l used 31 tagged passes against a limit of 6. Coupon n and the Mold L11 handoff count passed the DROP thresholds. The independent replay measured zero reachable removal at Bracket L5. Commit `ead89654` restored the 22L2 selector and retained the trace. The measured candidate is `62cd14d9`. The run ended at Step 2.

## Step 1 · Cause trace

The trace reproduced the 22L2 motion coordinates and kinds, pass and lead tags, gaps, exceptions, and fallbacks exactly on l, n, Bracket L0, and Mold L11. Run the probe with `S5_LEVEL_TRACK=1` and `S5_TRACE_LEVEL_CAUSES=1` to include the per-event attribution in the planner receipts. [Trace driver](trace_causes.py) · [Cause ledger](causes.csv)

A recorded lowering before the first removal is attributed to the start. After that, a load refusal indicates a level too deep, and a direction or geometry refusal is used as a proxy for a converging gap. A skipped stretch inherits the cause at its first chord. A stretch that begins with no new removal or refusal is attributed to a light pass, or to the pass end if it persists through the end. These are decision-time classifications. A geometry refusal can also indicate a domain boundary or failure to project onto the level.

The area estimate counts section residue inside the nominal swept capsule but outside the accepted capsule, before emitting the chord. It deduplicates cells within each leftover stretch. A lowering uses that chord's nominal level and a stretch uses the whole pass's target level. Events can overlap, and a later pass can remove the same material. An unavailable or illegal nominal projection contributes zero area. The estimate measures area at the section floor. Scheduled load refusals also account for stock above it.

Each cell gives the count and estimated area in mm².

| Case | Event | Too deep | Too shallow | Pass end | Start | Converging gap |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| l | Leftover | 4 / 1.635 | 11 / 35.613 | 5 / 1.995 | 0 / 0 | 14 / 1.705 |
| l | Lowering | 23 / 25.805 | 0 / 0 | 0 / 0 | 0 / 0 | 699 / 0.044 |
| n | Leftover | 0 / 0 | 3 / 0 | 3 / 0 | 1 / 6.513 | 8 / 0.220 |
| n | Lowering | 24 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 1172 / 0.202 |
| Bracket L0 | Leftover | 5 / 5.546 | 51 / 104.396 | 19 / 15.750 | 3 / 2.312 | 11 / 0 |
| Bracket L0 | Lowering | 57 / 50.238 | 0 / 0 | 0 / 0 | 10 / 0 | 7814 / 2.874 |
| Mold L11 | Leftover | 13 / 114.671 | 113 / 46.450 | 41 / 0.791 | 4 / 0.448 | 26 / 6.759 |
| Mold L11 | Lowering | 243 / 52.559 | 0 / 0 | 0 / 0 | 163 / 7.770 | 2587 / 1.793 |

## Step 2 · Bracketed level

The selector bisected the field level six times between zero and the active component peak and chose the candidate whose maximum sampled engagement was closest to the aim. It sampled intersections with lattice lines spaced approximately half a tool radius apart. Each station used a virtual preceding cutter position one angular-probe pitch back and took the larger of the section and scheduled-stock estimates when scheduled stock was available. The probes made no sweeps. The marcher then used the existing chronological chord checks and local lowering.

The thin-band lookahead sampled the material beyond the proposed sweep along the field normal. For a sampled remainder under the larger of R/4 and 1.25 stepovers, it tried taking the remainder in one pass, then tried splitting the width at its midpoint if the terminal estimate could not support that pass. On l, the recorded choices were 14 aimed levels, 8 finish levels, and 4 split levels.

| Gate | 22L2 tracker | Step 2 | Limit | Result |
| --- | ---: | ---: | ---: | --- |
| l tagged passes | 35 | 31 | 6 | Fail |
| n tagged passes | 17 | 16 | 18 | Pass |
| Mold L11 leftover handoffs | 158 | 59 | 79 | Pass |

The first l level moved from 0.11363108 to 0.26247781, improving its error against the current planner's 0.26915433 from −57.78% to −2.48%. The pass endings still fragmented. Twenty-three of l's 26 removing tracker passes reported a geometry refusal. The other three ended at an open stock edge or completed a lap. The geometry refusal covers both domain clearance and failure to advance onto the level. The first n level moved from 0.10349156 to 0.12135421 against the current planner's 0.09276096.

| Case | Load samples | Attempted certificates | Emitted tracker chords | Samples / chord | Certificates / chord | Leftovers recorded / handed off |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| l | 3,239 | 2,005 | 1,825 | 1.775 | 1.099 | 30 / 0 |
| n | 4,631 | 1,507 | 1,475 | 3.140 | 1.022 | 16 / 0 |
| Bracket L5 | 230 | 20 | 10 | 23.000 | 2.000 | 0 / 0 |
| Mold L11 | 17,994 | 7,292 | 7,206 | 2.497 | 1.012 | 117 / 59 |

The denominators count tracker cutting chords, including departures. Certificates count body and departure attempts, including failed checks that led to a shorter or lower chord. Bracket L5 emitted ten cutting chords without a removing tracked pass.

## Coverage and cycle time

Coverage, slivers, cleanup, and wall skin come from independent stock replay. Wall length over tolerance is measured against the stock-to-leave allowance and evaluator tolerance. Plan time is the minimum of three per-level times with four Rayon workers configured. Each case reproduced the same path, tags, and tracker counts across the three repeats. Exact-stop times use the production post for Bracket and Mold and the axis-wise stop model for the coupons. Non-cutting time here sums travel and fed links. [Step 2 metric ledger](metrics.csv) · [22L2 metric ledger](../run22L2/metrics.csv)

| Case | Tracker | Coverage | Slivers / mm² | Cleanup | Wall length over tolerance mm | Plan s | Exact-stop cut / noncut s | Blended cut / noncut s |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| l | 22L2 | 100.000% | 0 / 0.000 | 0 | 0.00 | 0.752 | 49.27 / 97.64 | 17.12 / 38.21 |
| l | Step 2 | 100.000% | 0 / 0.000 | 0 | 0.00 | 0.713 | 60.42 / 68.56 | 17.20 / 25.88 |
| n | 22L2 | 100.000% | 0 / 0.000 | 0 | 0.00 | 2.067 | 149.84 / 79.87 | 47.22 / 27.28 |
| n | Step 2 | 100.000% | 0 / 0.000 | 0 | 0.00 | 1.011 | 98.91 / 28.02 | 33.21 / 12.90 |
| Bracket L5 | 22L2 | 100.000% | 0 / 0.000 | 0 | 0.00 | 1.929 | 88.96 / 18.94 | 37.05 / 17.90 |
| Bracket L5 | Step 2 | 0.000% | 0 / 0.000 | 0 | 80.00 | 1.944 | 0.13 / 1.73 | 0.11 / 0.38 |
| Mold L11 | 22L2 | 86.968% | 82 / 57.850 | 0 | 183.81 | 15.202 | 603.55 / 100.33 | 176.55 / 100.36 |
| Mold L11 | Step 2 | 87.486% | 81 / 56.101 | 2 | 172.58 | 9.594 | 388.62 / 71.28 | 118.08 / 72.18 |

The Step 2 Bracket L5 prefix posted a 4.45 mm floor stroke and 8.19 mm² of removal in the production stock model. The independent evaluator measured zero reachable removal. Mold L11 cut horizontally and had 87.486% coverage against 92.780% for the current planner. The production prefix receipts showed zero omitted cuts, omitted entries, rapid collisions, wrong-direction contact, and engaged fed links at both target levels. The prefix harness exited 101 on whole-operation assertions with empty suffixes. Mold also lacked horizontal cutting at L4, L5, L7, L8, and L10.

## Restored tracker

Bracket L0–L6 reproduced the prior motions, pass and lead tags, gaps, exceptions, fallbacks, and finishing stretches exactly. Production camcheck exited 0. All seven levels cut horizontally, with zero omitted cuts, omitted entries, rapid collisions, wrong-direction contact, engaged fed links, or entry violations. The restored operation used 1131.42 s of posted exact-stop cutting and 158.26 s of travel. Bracket L5 restored the open-floor admission and the path that independently cleared 100% of reachable stock with zero slivers and zero wall length over tolerance. [Reproduced 22L2 per-level ledger](../run22L2/bracket-camcheck.csv)

All four base/double pairs exactly matched their scaled XYZ motion coordinates, motion kinds, and pass tags on both the rejected candidate and the restored tracker. Ten focused wavefront tests passed and one fixture remained ignored. The DROP stopped the candidate before Steps 3–5 and the 32-variant acceptance matrix. [Exact doubling ledger](doubles.csv)

## Reproduction

Build `b502939f` in the Chipwise Nix shell for the cause trace or the restored tracker. Build `62cd14d9` for the Step 2 candidate. For each revision use `CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 nix develop ~/src/github.com/gardnervickers/chipwise -c cargo build --release --offline -j 8 --manifest-path cam/spikes/s5-front/Cargo.toml` and freeze the resulting binary outside the build directory.

Run `trace_causes.py` with the trace binary, a fresh scratch directory, and a CSV destination. For the Step 2 metrics, pass the candidate binary, a fresh scratch directory, and `--case l-asymmetric-skin/base --case n-short-side-band/base --case bracket-l5 --case mold-l11` to `measure.py measure --stage all`. The production Bracket replay uses the full schedule and posted model as documented in 22L2. [Cause driver](trace_causes.py) · [Measurement driver](../run22L/measure.py) · [Production replay](../run22L2/report.md)
