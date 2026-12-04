# S5 run 44 · Continuous proof refusals

## Kernel entries on the arrival stock

I replayed the eight frozen Run 43 Mold L11 strokes at wavefront's 87.2012% arrival and tracker Auto's 91.8011% arrival, using the original chronological sweeps and the normal 50.130296° ceiling. The tracker stock and reach results came from the frozen 05f3081f receipt. Each test starts from the same arrival stock. Within a stroke, the per-chord diagnostic stamps each preceding kernel chord even after a refusal, so later rows describe what the tool would meet if it continued. The first failure in each stroke decides that stroke. All 470 tested chords pass their centre-domain and protected-clearance checks.

Removing the budget alone certified 200 of 235 wavefront chords and 167 of 235 tracker chords. The other 35 and 68 hit the proof's R/16,384 travel-subdivision floor. At R = 6 mm, this is 0.000366 mm. There was no remaining budget exhaustion. The original proof exits on the first ambiguous subinterval, sometimes just as a chord crosses the limit. For example, wavefront chord 948 stopped on a right-load interval of 50.111389°–50.136108°. A later station on the same chord has a conservative lower bound of 75.072°.

To decide those 103 chords, I used the two original probe radii and the original per-band swept prefix. At a fixed station, circle–circle and circle–segment intersections partition the forward probes into angular intervals of constant occupancy. I checked the old swept capsules and section polygon membership over those intervals, inflated prior capsules by 10⁻⁸ mm, and trimmed 2 × 10⁻⁹ rad at each angular event. I included 17 equally spaced stations plus the native refusal location and a nearby station. Every ambiguous chord then had a material witness above 50.130296°. One such station is sufficient to reject the whole chord. The table gives a lower bound on the peak for refused chords, and the native certified upper bound for accepted chords. It gives no exact maximiser for the continuous peak.

| Arrival stock | Kernel chord range | Kernel mask area, mm² | Chords pass / load / climb | First load chord | Peak load on refused chords ≥ | Peak on passing chords ≤ | Native checks | Native CPU, s | Station CPU, s |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Wavefront | 867–937 | 0.070 | 67 / 4 / 0 | 934 | 68.733° | 45.000° | 1,164,009,848 | 9.177 | 11.375 |
| Wavefront | 939–949 | 0.562 | 9 / 2 / 0 | 948 | 75.072° | 45.000° | 297,932,811 | 3.079 | 4.096 |
| Wavefront | 951–960 | 1.169 | 7 / 3 / 0 | 958 | 75.739° | 45.000° | 500,912,238 | 5.740 | 4.350 |
| Wavefront | 964–1018 | 2.338 | 52 / 3 / 0 | 1016 | 76.712° | 47.813° | 522,494,949 | 5.815 | 3.025 |
| Wavefront | 1020–1029 | 3.217 | 5 / 5 / 0 | 1025 | 79.504° | 45.000° | 740,236,061 | 10.470 | 3.592 |
| Wavefront | 1033–1089 | 2.900 | 53 / 4 / 0 | 1086 | 80.857° | 45.000° | 530,423,294 | 6.628 | 2.034 |
| Wavefront | 1091–1102 | 3.331 | 6 / 6 / 0 | 1097 | 84.584° | 45.000° | 836,841,254 | 12.057 | 2.424 |
| Wavefront | 1104–1112 | 3.164 | 1 / 8 / 0 | 1105 | 88.784° | 45.000° | 1,365,998,384 | 18.745 | 2.834 |
| Tracker Auto | 867–937 | 0.070 | 64 / 7 / 0 | 931 | 90.000° | 45.000° | 1,775,841,383 | 18.649 | 12.535 |
| Tracker Auto | 939–949 | 0.562 | 6 / 5 / 0 | 945 | 90.000° | 45.000° | 774,890,388 | 11.919 | 5.516 |
| Tracker Auto | 951–960 | 1.169 | 3 / 7 / 0 | 954 | 90.000° | 45.000° | 753,509,588 | 17.100 | 4.957 |
| Tracker Auto | 964–1018 | 2.338 | 47 / 8 / 0 | 1011 | 90.000° | 45.000° | 1,007,247,044 | 20.583 | 3.217 |
| Tracker Auto | 1020–1029 | 3.217 | 0 / 10 / 0 | 1020 | 90.000° | — | 753,386,621 | 26.028 | 2.557 |
| Tracker Auto | 1033–1089 | 2.900 | 47 / 10 / 0 | 1080 | 90.000° | 45.000° | 1,162,295,676 | 26.968 | 1.399 |
| Tracker Auto | 1091–1102 | 3.331 | 0 / 12 / 0 | 1091 | 90.000° | — | 895,257,478 | 33.387 | 1.141 |
| Tracker Auto | 1104–1112 | 3.164 | 0 / 9 / 0 | 1104 | 90.000° | — | 724,905,752 | 31.044 | 0.596 |

Wavefront reached all eight starts. Tracker reached six, with reach failing first on 1020 and 1104. The cut-only test rejects all eight on both tapes. No complete stroke certifies, so the lifted-budget gain is **0 of 16.752 mm²** per tape. The tracker could reach the six other starts without removing stock, but every stroke still contains a near-90° witness. The first failed chords match the Run 43 cut-only proof stops on both tapes.

The full kernel replay used 71.711 CPU s on wavefront stock and 185.678 CPU s on tracker stock. Its median native check counts per chord were 200,388 and 135,230, with maxima of 395,386,319 and 417,478,650. The station diagnostics added 33.729 and 31.918 CPU s. CPU excludes planning or reloading the snapshot. [Wavefront per-chord ledger](/private/tmp/s5-run44/kernel-results/wave-late.tsv) · [Tracker per-chord ledger](/private/tmp/s5-run44/kernel-results/tracker-late.tsv)

## Budget-refused bite proposals

The measurement intercepts an actual original budget refusal. It rechecks the same candidate on the chronological stock at that call, then gives the planner its original refusal so the remainder of the trace stays comparable. A whole draft must prove every final chord, including coalesced chords, with preceding draft chords stamped. Constructed steps are provisional single-chord decisions, before the minimum-stroke check. Passing one does not imply an emitted bite or new final coverage. The Run 40 tracker L11 search and construction had zero budget-refused steps, so its rejection pool is empty here. The L11 bite rows are wavefront replays using the frozen incoming prefix.

I sampled refusal ordinals starting at one in each replay. The fixed-250,000 Run 39b L12 replay uses every third refusal. The Run 39c/40 L12 current-search replay uses every second. Run 40 L12 construction uses every eighth. Each L11 replay uses the first twelve odd refusal ordinals. The cohorts total 181 candidates. A candidate's area is the R/64 live target cells its draft would remove. The event sum can count a cell again when a different draft proposes removing it. The deduplicated area uses the union of sampled cells within the same level. Overlapping proposals are often mutually exclusive and both measures are distinct from level residue recovered.

| Level and arm | Original budget refusals | Sampled | Passed | Load / climb / interval floor | Event area, mm² | Passed event area, mm² | Unique area, mm² | Passed unique area, mm² | Proof checks | CPU, s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| L11 Run 39b fixed | 108 | 12 | 12 | 0 / 0 / 0 | 37.441 | 37.441 | 6.715 | 6.715 | 28,441,556 | 0.1215 |
| L11 Run 39c current | 40 | 12 | 12 | 0 / 0 / 0 | 34.796 | 34.796 | 11.294 | 11.294 | 27,578,167 | 0.1146 |
| L12 Run 39b fixed | 84 | 28 | 28 | 0 / 0 / 0 | 71.947 | 71.947 | 8.745 | 8.745 | 54,893,181 | 0.2058 |
| L12 Run 39c / 40 search | 72 | 36 | 36 | 0 / 0 / 0 | 88.436 | 88.436 | 8.719 | 8.719 | 71,225,129 | 0.2676 |
| L12 Run 40 constructed | 740 | 93 | 92 | 0 / 0 / 1 | 21.938 | 21.885 | 4.430 | 4.377 | 30,099,787 | 0.1108 |
| **Combined** | **1,044** | **181** | **180** | **0 / 0 / 1** | **254.558** | **254.505** | **26.596** | **26.596** | **212,237,820** | **0.8203** |

**Continue.** The unchanged lifted proof certifies 99.98% of sampled event area and reaches every sampled unique cell through at least one certified proposal. That clears the one-third bar even if the single undecided step remains refused. It represents 0.053 mm² and stopped after 1,594,720 checks with a left-side interval of 0°–0.008240°. The eight kernel trajectories are a separate cohort. Their failure does not erase the observed proof-budget effect on the planner's own candidates. [Proposal receipts](/private/tmp/s5-run44/bites) · [Measurement scripts](/private/tmp/s5-run44)

## Boundary proof

The continuous stock remains the section polygon intersection minus the chronological union of true-radius swept capsules. Both probe radii share the angular stencil. Point-to-capsule tests use the start or end cap directly when the projected point is outside the centre segment. Interior projections use the original division, including its original rounding. These shortcuts preserve both the capsule predicates and the existing dyadic upper bounds.

At a sharp event that leaves the interval proof ambiguous, the geometric branch computes angular intervals from exact circle and line intersections in the chord's frame. For a refusal at a fixed station it subtracts the union of conservative covered intervals from the material intervals. A positive left interval proves wrong-way contact, and a right interval above the ceiling proves overload. For an upper bound over a band it unions the angles that each convex swept capsule covers at both travel endpoints, then intersects the two probes' guaranteed-clear sets. This latter bound certifies the whole band because containment in a single convex capsule carries through the linear motion. Fixed stations can establish a refusal. Acceptance requires a full-band upper bound. A geometrically indeterminate result is still a refusal. There is no check counter that can exhaust and produce that outcome.

For the comparison, accepted peak means the continuous engagement upper bound, with a tolerance of 10⁻⁹°. For rejected strokes I compare the stationary geometric lower bound on peak, with 0.01° tolerance for the two independent ways of constructing and padding angular intervals. Those bounds bracket where the cut is allowed to run. The limits stay at 50.130296° normal, the pre-existing 1.25× finishing cap, climb only and `POSTED_TOLERANCE_MM = 0.0001 mm`.

| Frozen input | Chords | Boundary pass / load / climb | Agreement with completed reference | Maximum angle difference |
| --- | ---: | ---: | ---: | ---: |
| L11 kernel strokes on wavefront arrival stock | 235 | 200 / 35 / 0 | 235/235 | 0° pass bound, 0.005716° load witness |
| L11 kernel strokes on tracker arrival stock | 235 | 167 / 68 / 0 | 235/235 | 0° pass bound, 0.005716° load witness |
| L11 Run 39b fixed bite sample | 190 | 190 / 0 / 0 | 190/190 | 0° pass bound |
| L11 Run 39c bite sample | 157 | 157 / 0 / 0 | 157/157 | 0° pass bound |
| L12 Run 39b fixed bite sample | 320 | 320 / 0 / 0 | 320/320 | 0° pass bound |
| L12 Run 39c / 40 search bite sample | 444 | 444 / 0 / 0 | 444/444 | 0° pass bound |
| L12 Run 40 constructed-step sample | 93 | 92 / 0 / 1 | 93/93 | 0° pass bound |

The completed reference includes the independent geometric witness for constructed step 97. At its end station the right-load lower bound is 21.772246° and the left occupied angle is at least **0.037831°**. The lifted dyadic proof had stopped a little earlier while it could still only bound the left side by 0°–0.008240°. The geometric branch refuses it in climb. [Matched chord receipts](/private/tmp/s5-run44/shadow) · [Kernel candidate receipts](/private/tmp/s5-run44/new-kernel) · [Independent check of step 97](/private/tmp/s5-run44/fast/unknown-witness.log)

I measured old and new thread CPU on each chord of the same frozen Run 39c L12 emitted tape, from its first posted bite through the remainder of the level. Both received the same stock stamps and normal or recorded allowance ceiling. Over 3,139 cut chords, proof CPU fell from **0.553500 s to 0.492247 s (−11.07%)**. The 3,131 old passes still pass with bit-identical peak bounds. The other eight are all old budget refusals and all now certify. [Paired tape receipts](/private/tmp/s5-run44/l12-final-tape-cost.jsonl)

The paired Run 39c planner replay includes the provisional attempts as well. Across **24,831** calls, proof CPU was **4.717467 → 4.654870 s (−1.33%)**, with all 24,757 shared pass decisions and their peak bounds unchanged and 74 budget stops newly certified. The two earlier lookup experiments were slower (+6.68% and +27.05% on the same replay). I kept the cap-distance shortcut. The full verdict table uses the identical boundary branch from the earlier direct comparison. The final hot-loop change is the same clamped projection expressed with explicit cap cases, and the final paired replay verifies that change on all 24,831 calls. [Paired planner proof receipts](/private/tmp/s5-run44/l12-final-cost.jsonl)

## Targeted planner and posting gates

The primary L11/L12 rows use isolated replays with their archived Run 39c incoming sweeps and cursor. The L12 carried-stock replay uses the new L11 output as well. Run 39c's **760.605 mm²** reachable residue and the kernel's **350.271 mm²** are whole Mold schedule references. This run measures two levels.

| Mold level | Flags off residue, mm² | Run 39c on, mm² | Run 44 on, mm² | Kernel, mm² | Run 44 bite strokes / length | Retained planner time off → on, s | Isolated process wall off → on, s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| L11 | 344.962 | 344.962 | 331.365 | 170.886 | 10 / 47.250 mm | 18.699 → 74.909 | 33.46 → 604.77 |
| L12 | 209.153 | 190.767 | 188.807 | 122.625 | 4 / 24.369 mm | 12.794 → 53.961 | 22.88 → 101.00 |

L11's original paired search replay took 111.22 s of process wall time with both flags on. The run-wide 604.77 s clock includes work outside the retained plan's 74.909 s receipt. Two stack samples taken several minutes apart were entirely in wall-span arrival checking after a bite, subdividing the ordinary continuous proof. The new run admitted ten bites with 37.397 mm² of summed bite removal and recovered 13.597 mm² of net reachable residue. The corresponding L12 paired search control took 106.57 s. Four emitted bites account for 17.657 mm² of summed bite removal and the level gains 1.960 mm² against Run 39c. The new L11 verifier also reports one in-cut reversal against zero in the control. [L11 process profile](/private/tmp/s5-run44/levels/l11-on/profile-late.txt) · [Targeted plan and gate receipts](/private/tmp/s5-run44/levels)

| Level / flags | Uncertified links | Independent wrong / over-normal, mm | Floor rapid failures / checks | Entry comparison | Source cut / entry omissions | Native decoded cut chords present | Single-chord bites |
| --- | ---: | ---: | ---: | --- | ---: | ---: | ---: |
| L11 off | 0 | 0 / 0 | 0 / 1 | 206 frozen ramp chords, unchanged | 0 / 0 | 20,649 / 20,649 | 0 |
| L11 on | 0 | 0 / 0 | 0 / 2 | 206 frozen ramp chords, unchanged | 0 / 0 | 20,378 / 20,378 | 0 |
| L12 off | 0 | 0 / 0 | 0 / 0 | No intentional descent chord | 0 / 0 | 18,498 / 18,498 | 0 |
| L12 on | 0 | 0 / 0 | 0 / 0 | No intentional descent chord | 0 / 0 | 18,726 / 18,726 | 0 |

The zero-gate equivalents use the spike's link-certificate and omission rounds, independent continuous planar direction and load, the spike's floor rapid certificate and the unchanged entry tape. The pinned production libraries post and decode the two target chord tapes. The full production collision and entry oracles require the whole schedule. The legacy planar evaluator counts 6 → 198 L11 and 0 → 103 L12 links against its inflated raster test. The separate true-radius chronological decoded audit below checks all floor-fed links on those paths and finds zero live-stock contacts. The protected and domain deviations on the bite and fed paths stay within the shared posting tolerance and below the corresponding ordinary cut maxima.

| Level / flags | Decoded floor feeds checked | Stock contacts | Added bite/link max inside protected radius, mm | Added bite/link max outside domain, mm | Max bite/link chord departure from source, mm | Ordinary cut max protected / domain deviation, mm |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| L11 off | 73 | 0 | 0 | 0 | 0.000063234 | 0.000950637 / 0.000061018 |
| L11 on | 420 | 0 | 0.000006585 | 0.000006498 | 0.000068162 | 0.000950637 / 0.000056000 |
| L12 off | 158 | 0 | 0 | 0 | 0.000066138 | 0.000924992 / 0.000066462 |
| L12 on | 465 | 0 | 0.000033427 | 0.000033427 | 0.000069669 | 0.000924992 / 0.000066462 |

The L11 bite strokes contain 10–19 decoded cut chords each. L12's contain 10–22. The largest certified bite bounds are 50.097656° and 49.218750° respectively. Both flags-off canonical path payloads and both restricted native NC programs are byte-identical to the corresponding `bb06c065` controls. [Independent planar measurements](/private/tmp/s5-run44/levels/independent.log) · [Decoded geometry measurements](/private/tmp/s5-run44/levels/strict.log)

With Run 44 L11's new stock and departure pose carried into L12, its incoming record changes and its L12 after-path and decoded NC stay byte-identical to the matched-prefix L12 on run. It again leaves **188.806641 mm²**, with four strokes, 24.369 mm cutting, zero wrong-direction and above-normal length, retained plan time 53.863 s and process wall time 100.61 s. [Carried-stock receipt](/private/tmp/s5-run44/levels/l12-carry)

## Scope and Box verification

The worktree change is limited to `src/plan/continuous_cut.rs`, its new `continuous_cut/boundary.rs` and this report and marker. The existing bite flag remains the activation point. The default planner, production sources and read-only tracker worktree were untouched. The fixture-literal scan of added planner lines found zero matches for the prohibited dimensions, sample names, level literals and witness coordinates. Builds and replays were serial under `nice -n 15`, four Cargo build jobs, four test threads and one Rayon thread. The worktree passed `cargo check --locked --offline -j 4`. There was no commit.

On the Box, run all 64 coupon variants before samples. Check default byte parity, decoded source coverage and independent engagement, including p mirror and the inherited t/u rotate coverage receipts. Then run the pinned production camcheck for Bracket, Mold and Manifold in both flag modes. Compare all 37 levels for default byte parity, complete posted coverage, the six production zero gates, strict decoded geometry, no single-chord bites, independent direction and engagement, and residue. Report the new whole-Mold sum against 760.605 and 350.271 mm². Profile L11's ordinary wall trials after the first bite with the whole-schedule chronology. The Mac ran no coupon matrix, three-sample production check or 37-level parity run.
