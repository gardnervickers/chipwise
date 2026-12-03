# S5 run 17d

Mold L12 meets the run 15d time target and the three scheduled samples pass the posted gates. The staged twin comparison is **16/16 rotate, 16/16 shift, 2/16 mirror and 16/16 doubled**. Run 17c measured 15/16, 16/16, 2/16 and 16/16. The strict mirror target remains open.

## Orientation changes and remaining decisions

- **#1.** Use a stock-boundary edge or radial vertex when the chart's geometric landmarks tie. The datum moves with the section and closes the k rotation. A truly symmetric ring can still change the datum if its serialization is reindexed.
- **#7/#16.** Project the vector offset seam before resampling. The phase of the offset no longer comes from Clipper's first vertex. Choosing and certifying the starts and exits of open cuts remains directional.
- **#12.** Sample pocket increments from both sides of the projected seam. This removes the earlier d and e isovalue discrepancies. The open exterior increment still samples from directed contour order.
- **#13.** Use both directions to find each connected low-floor span with a loaded chord and bridge short legal gaps from the frozen loaded mask. The directed approach and runout still provide room for tangent arrival and exit at the appropriate climb ends. Cyclic cap limits and arrival ordering remain open.
- **#26.** The entry expansion puts the first part of a climb loop between the two nominal contours. Reflection expands the opposite physical part first. The swept envelopes already differ at the next trim on d, e and i. This differs from deciding how to group the same loaded chords.
- **#27.** Let the posted schedule certify the axial arrival and any staged or tangent lead on open harmonic rungs. A plan with omitted source cut or entry chords is discarded and replanned with local arrival checks using the same incoming stock.

The L6 regression attributed to undirected trim in the 17c note did not reproduce. A clean 17c build with the archived symmetric grouping and shorter cyclic caps retained all 47 tags, 10,385 path points and zero posted omissions. The older missing-L6 receipts had zero accepted chains and `field_owned=true`, which prevented the distance fallback. They reproduce the dispatcher failure introduced by `97c2ba83`. The symmetric-cap control's measured cost was on L11. Its reachable uncut area grew from about 575 to 741 mm². The grouping-only control retained the longer directed approach and reduced that area to about 460 mm². [Symmetric-cap Mold replay](/private/tmp/s5-run17d/trim-agent/symmetric-mold/after-camcheck.json)

The 17c pre-grouping probes counted five high-floor chords on base d versus zero on its mirror at the first discrepant trim. On e the count was one versus zero, and on i zero versus one. i was at nearly identical phase in both plans. This is why changing interval grouping alone failed to align those trims. [Probe traces](/private/tmp/s5-run17d/trim-agent)

- **a and l.** A wider lead is needed at the chosen climb start. Swapping direction moves the lead to the opposite end. On a the first tagged endpoints still differ by about 3 mm after the climb swap. l also has an unequal first core crop.
- **b and Bracket L4.** The first accepted corner caps in b still occupy different physical corners. Bracket's checked arrival and legal exit use different crop lengths. In 17c its first lead-free core endpoints still differed by about 2.5 mm after allowing the swap.
- **f, h, i and j.** The harmonic pocket attempt hands off to wall-distance recovery after entry. The reflected f accepts 82 wall offsets and 19 corner peels, versus 90 and nine on the base. The mirrored h accepts 64 wall offsets versus 47. The i and j mirrors accept fewer wall offsets and leave more stock. The first f and j station mismatches are within the emitted fallback sequence. The exact earlier fallback decisions remain unresolved.
- **g.** The bank-order control paired the first rails within 0.53 mm but the tip cleanup still differed. The symmetric-taper control paired all stations within 0.19 mm and moved a 41 mm rapid to a different position in the link sequence. It increased reachable residue and dropped useful tip trochoids. The existing slot behavior remains in the candidate. [Slot controls](/private/tmp/s5-g-stations.IIPH9F)
- **k.** Reflection still moves the wall seam and reverses the side on which the terminal blend carries its full-wall overlap. The prescribed rotation now preserves both passes.
- **Manifold L5 and Mold L11.** Manifold's first discrete mismatch moves from the traced fronts to trim groups. Mold still has an early connected-stock witness difference and a later mismatch in the number of trimmed intervals. The accepted families and remaining stock still differ.

## Twin table

Each cell gives regions / emitted pass tags / distinct families, then cut length (mm) / reachable residue (mm²) on the base reach lattice. Values are 17c → 17d. The doubled twin is expressed in base units. The last column gives the first staged rotate and mirror discrepancy.

| Case | Base | Rotate 37° | Shift | Mirror | 2× | First rotate / mirror difference, 17c → 17d |
| --- | --- | --- | --- | --- | --- | --- |
| a-straight-band | 1/17/1 · 496.1 / 61.59 → 1/17/1 · 496.1 / 61.59 | 1/17/1 · 496.1 / 61.59 → 1/17/1 · 496.1 / 61.59 | 1/17/1 · 496.1 / 61.59 → 1/17/1 · 496.1 / 61.59 | 1/17/1 · 496.1 / 61.64 → 1/17/1 · 496.1 / 61.64 | 1/17/1 · 496.1 / 61.59 → 1/17/1 · 496.1 / 61.59 | match / stations → match / stations |
| b-convex-band | 1/34/1 · 1255.6 / 1.20 → 1/33/1 · 1255.4 / 1.20 | 1/34/1 · 1255.6 / 1.20 → 1/33/1 · 1255.4 / 1.20 | 1/34/1 · 1255.6 / 1.20 → 1/33/1 · 1255.4 / 1.20 | 1/34/1 · 1255.6 / 1.20 → 1/33/1 · 1255.4 / 1.20 | 1/34/1 · 1255.6 / 1.20 → 1/33/1 · 1255.4 / 1.20 | match / stations → match / stations |
| c-round-pocket | 1/18/3 · 705.3 / 2.53 → 1/18/3 · 705.3 / 2.53 | 1/18/3 · 705.3 / 2.53 → 1/18/3 · 705.3 / 2.53 | 1/18/3 · 705.3 / 2.53 → 1/18/3 · 705.3 / 2.53 | 1/18/3 · 705.3 / 2.53 → 1/18/3 · 705.3 / 2.53 | 1/18/3 · 705.3 / 2.53 → 1/18/3 · 705.3 / 2.53 | match / match → match / match |
| d-off-centre-rectangle | 1/197/3 · 5342.8 / 0.98 → 1/197/3 · 5342.8 / 0.98 | 1/197/3 · 5342.8 / 0.98 → 1/197/3 · 5342.8 / 0.98 | 1/197/3 · 5342.8 / 0.98 → 1/197/3 · 5342.8 / 0.98 | 1/201/3 · 5343.0 / 0.98 → 1/201/3 · 5343.0 / 0.98 | 1/197/3 · 5342.8 / 0.98 → 1/197/3 · 5342.8 / 0.98 | match / trims → match / trims |
| e-one-boss | 2/72/3 · 1133.2 / 820.22 → 2/72/3 · 1133.2 / 820.22 | 2/72/3 · 1133.2 / 820.22 → 2/72/3 · 1133.2 / 820.22 | 2/72/3 · 1133.2 / 820.22 → 2/72/3 · 1133.2 / 820.22 | 2/82/3 · 1174.7 / 801.12 → 2/82/3 · 1174.7 / 801.12 | 2/72/3 · 1133.2 / 820.22 → 2/72/3 · 1133.2 / 820.22 | match / trims → match / trims |
| f-two-bosses | 2/119/3 · 1740.1 / 77.61 → 2/119/3 · 1740.1 / 77.61 | 2/119/3 · 1740.1 / 77.61 → 2/119/3 · 1740.1 / 77.61 | 2/119/3 · 1740.1 / 77.61 → 2/119/3 · 1740.1 / 77.61 | 2/121/3 · 1744.9 / 89.25 → 2/121/3 · 1744.9 / 89.25 | 2/119/3 · 1740.1 / 77.61 → 2/119/3 · 1740.1 / 77.61 | match / passes → match / passes |
| g-narrow-channel | 1/7/3 · 84.7 / 30.90 → 1/7/3 · 84.7 / 30.90 | 1/7/3 · 84.7 / 30.90 → 1/7/3 · 84.7 / 30.90 | 1/7/3 · 84.7 / 30.90 → 1/7/3 · 84.7 / 30.90 | 1/7/3 · 84.7 / 30.90 → 1/7/3 · 84.7 / 30.90 | 1/7/3 · 84.7 / 30.90 → 1/7/3 · 84.7 / 30.90 | match / stations → match / stations |
| h-bottleneck | 1/90/2 · 1075.4 / 822.34 → 1/90/2 · 1075.4 / 822.34 | 1/90/2 · 1075.4 / 822.34 → 1/90/2 · 1075.4 / 822.34 | 1/90/2 · 1075.4 / 822.34 → 1/90/2 · 1075.4 / 822.34 | 1/107/2 · 1166.9 / 742.54 → 1/107/2 · 1166.9 / 742.54 | 1/90/2 · 1075.4 / 822.34 → 1/90/2 · 1075.4 / 822.34 | match / passes → match / passes |
| i-funnel | 1/86/2 · 1489.0 / 186.54 → 1/86/2 · 1489.0 / 186.54 | 1/86/2 · 1489.0 / 186.54 → 1/86/2 · 1489.0 / 186.54 | 1/86/2 · 1489.0 / 186.54 → 1/86/2 · 1489.0 / 186.54 | 1/83/2 · 1463.8 / 212.36 → 1/83/2 · 1463.8 / 212.36 | 1/86/2 · 1489.0 / 186.54 → 1/86/2 · 1489.0 / 186.54 | match / trims → match / passes |
| j-reserved-bore | 1/93/2 · 1074.2 / 208.46 → 1/93/2 · 1074.2 / 208.46 | 1/93/2 · 1074.2 / 208.46 → 1/93/2 · 1074.2 / 208.46 | 1/93/2 · 1074.2 / 208.46 → 1/93/2 · 1074.2 / 208.46 | 1/68/2 · 832.2 / 405.37 → 1/68/2 · 832.2 / 405.37 | 1/93/2 · 1074.2 / 208.46 → 1/93/2 · 1074.2 / 208.46 | match / passes → match / passes |
| k-one-pass-skin | 1/2/1 · 316.0 / 2.27 → 1/2/1 · 316.0 / 2.27 | 1/3/2 · 316.3 / 9.04 → 1/2/1 · 316.0 / 2.27 | 1/2/1 · 316.0 / 2.27 → 1/2/1 · 316.0 / 2.27 | 1/2/1 · 316.1 / 2.27 → 1/2/1 · 316.1 / 2.27 | 1/2/1 · 316.0 / 2.27 → 1/2/1 · 316.0 / 2.27 | passes / stations → match / stations |
| l-asymmetric-skin | 1/18/2 · 682.8 / 2.29 → 1/18/2 · 683.4 / 2.29 | 1/18/2 · 682.8 / 2.29 → 1/18/2 · 683.4 / 2.29 | 1/18/2 · 682.8 / 2.29 → 1/18/2 · 683.4 / 2.29 | 1/18/2 · 682.8 / 2.29 → 1/18/2 · 683.4 / 2.29 | 1/18/2 · 682.8 / 2.29 → 1/18/2 · 683.4 / 2.29 | match / stations → match / stations |
| m-tool-diameter | 0/0/0 · 0.0 / 0.00 → 0/0/0 · 0.0 / 0.00 | 0/0/0 · 0.0 / 0.00 → 0/0/0 · 0.0 / 0.00 | 0/0/0 · 0.0 / 0.00 → 0/0/0 · 0.0 / 0.00 | 0/0/0 · 0.0 / 0.00 → 0/0/0 · 0.0 / 0.00 | 0/0/0 · 0.0 / 0.00 → 0/0/0 · 0.0 / 0.00 | match / match → match / match |
| bracket-l4 | 1/18/1 · 1134.0 / 0.29 → 1/18/1 · 1134.2 / 0.29 | 1/18/1 · 1134.0 / 0.29 → 1/18/1 · 1134.2 / 0.29 | 1/18/1 · 1134.0 / 0.29 → 1/18/1 · 1134.2 / 0.29 | 1/18/1 · 1133.7 / 0.29 → 1/18/1 · 1134.3 / 0.29 | 1/18/1 · 1134.0 / 0.29 → 1/18/1 · 1134.2 / 0.29 | match / stations → match / stations |
| manifold-l5 | 3/30/3 · 1021.0 / 1087.91 → 3/31/3 · 1065.4 / 1066.59 | 3/30/3 · 1021.0 / 1087.91 → 3/31/3 · 1065.4 / 1066.59 | 3/30/3 · 1021.0 / 1087.91 → 3/31/3 · 1065.4 / 1066.59 | 3/29/3 · 973.7 / 1094.65 → 3/32/3 · 1078.6 / 1053.47 | 3/30/3 · 1021.0 / 1087.91 → 3/31/3 · 1065.4 / 1066.59 | match / fronts → match / trims |
| mold-l11 | 3/129/4 · 5370.4 / 263.94 → 3/155/4 · 5459.5 / 272.01 | 3/129/4 · 5370.4 / 263.94 → 3/155/4 · 5459.5 / 272.01 | 3/129/4 · 5370.4 / 263.94 → 3/155/4 · 5459.5 / 272.01 | 3/157/4 · 5318.0 / 234.74 → 3/152/4 · 5386.2 / 234.74 | 3/129/4 · 5370.4 / 263.94 → 3/155/4 · 5459.5 / 272.01 | match / trims → match / trims |

All 80 plans and tagged comparisons completed. The independent geometry replay flags 15 paths for uncleared links (a, l and Manifold L5) and 5 isolated Manifold paths for unrecorded engagement above the normal ceiling. The comparable 17c counts were 15 and one. The 17d unrecorded travel is 0.250 mm on each of the base, rotate, shift and 2× paths, and 0.090 mm on the mirror. These exceptions prevent complete twin acceptance. [17d twin traces](/private/tmp/s5-run17d/final-twins/orientation.json) · [17c twin traces](/private/tmp/s5-run17c/guarded-twins/orientation.json)

A conservative half-degree margin in the front probe removed the four corresponding base-frame excursions in a control and retained a reflected excursion. The same control raised posted L12 cutting to 396.064 s and therefore exceeded the 15d target. The 17d candidate uses the original angular ceiling check. [Probe control replay](/private/tmp/s5-run17d/angle-posted/mold/after-camcheck.json)

## Mold L12 cost

The 17c solver reached the first loaded fronts at the outside corners of the left bay. Its local certificate checked descent against virgin stock plus the current level's cuts. The useful first front started inside the blank's axial footprint. The later schedule could connect to it from open air by cutting a certified lead, which the local arrival check could not propose. After three attempts the level accepted zero harmonic rungs and used the exterior offset-ring fallback. The 17c machinist view shows a dense set of short corner arcs and nested bands around the round island, with repeated feed returns between the two shoulders next to the dividing wall. The 17d view shows long harmonic sweeps from one shoulder around the island to the other, with a short terminal group that includes the far outside perimeter. [17c machinist view](/private/tmp/s5-run17d/reference/17c/machinist-level-12.png) · [17d machinist view](/private/tmp/s5-run17d/final-posted/mold/machinist-level-12.png)

Time comes from actual posted blocks. A block is charged to its first source chord's pass or the next pass for approach moves between passes. The pass family label `offset_ring` covers both the 17c vector fallback and the ordinary harmonic rungs in 15d and 17d. 17d L12 uses 24 open-edge leads and five staged edge leads.

| Run | Family | Pass tags | Cutting (s) | Fed links (s) | Rapids (s) | Total (s) |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 15d | `offset_ring` | 49 | 337.604 | 31.175 | 21.013 | 389.791 |
| 15d | `wall_offset` | 11 | 7.399 | 2.795 | 1.398 | 11.592 |
| 15d | **L12 total** | 60 | 345.002 | 33.970 | 22.411 | 401.383 |
| 17c | `offset_ring` | 124 | 843.941 | 104.599 | 17.566 | 966.107 |
| 17c | **L12 total** | 124 | 843.941 | 104.599 | 17.566 | 966.107 |
| 17d | `offset_ring` | 35 | 309.079 | 19.652 | 20.304 | 349.034 |
| 17d | `one_way_offset` | 3 | 15.419 | 0.332 | 0.734 | 16.486 |
| 17d | **L12 total** | 38 | 324.498 | 19.984 | 21.038 | 365.520 |

The posted cut length at L12 is 3,810.1 mm in 15d, 9,654.8 mm in 17c and 3,706.9 mm in 17d. Posted removed floor area is 3,127.4, 3,522.3 and 3,348.3 mm² respectively. The 17d plan records 585.4 mm² of reachable uncut stock concentrated at the shoulders. The comparable 15d and 17c planner totals are 584.6 and 184.9 mm². The posted area measures the replay slice after the earlier scheduled cuts. The planner gap measures reachable residue in the section. Zero omitted source chords refers to the commanded cuts.

## Final posted replay

Non-cutting time is fed links plus rapids, exclusive of entry. The 109.273 s value came from 17b's Mold schedule, which lacked cutting at L6 and L12. Run 15d's complete Mold schedule reports 233.563 s of non-cutting time.

| Sample | Fed-link contacts | Wrong direction | Rapid collisions | Omitted cut / entry | Cycle 17c → 17d / kernel (s) | Non-cutting 17c → 17d / kernel (s) | Plan 17c → 17d / budget (s) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | 0 | 0 | 0 | 0 / 0 | 471.604 → 472.057 / 1342.299 | 95.788 → 95.855 / 622.617 | 2.499 → 2.712 / 3 |
| Manifold | 0 | 0 | 0 | 0 / 0 | 1919.158 → 1984.544 / 2601.596 | 152.782 → 140.283 / 844.841 | 2.883 → 2.938 / 3 |
| Mold | 0 | 0 | 0 | 0 / 0 | 1966.289 → 1407.018 / 1720.449 | 297.490 → 223.539 / 542.651 | 4.062 → 3.805 / 5 |

- Bracket [posted receipt](/private/tmp/s5-run17d/final-posted/bracket/after-camcheck.json) · [focused replay log](/private/tmp/s5-run17d/final-posted/bracket/replay.log).
- Manifold [posted receipt](/private/tmp/s5-run17d/final-posted/manifold/after-camcheck.json) · [focused replay log](/private/tmp/s5-run17d/final-posted/manifold/replay.log).
- Mold [posted receipt](/private/tmp/s5-run17d/final-posted/mold/after-camcheck.json) · [focused replay log](/private/tmp/s5-run17d/final-posted/mold/replay.log).

## Checks and scope

The spike's focused release tests passed 60 checks, with one existing ignored test. The release builds used the project Nix shell and offline Cargo with eight build jobs. Plans and replays ran with one thread. All 37 scheduled levels had identical paths, tags, and transfers across two runs. The production replay used a scratch copy with the existing vendor checkout because this worktree lacks the vendored dependency tree. An invalid cutter radius produced an `unplanned_section` gap with level, reason and area. Arbitrary-input panic freedom remains unverified.

The added-source literal scan found zero fixture dimensions (`114`, `84`, `104`, `74`, `8.4`, `16.8`), sample names, hard-coded level/depth comparisons or coordinate pairs. `git diff --check` passed. Fixture and level values in this report are observations. [Scanned source additions](/private/tmp/s5-run17d/added-source.txt)

Changed code is `src/main.rs`, `src/plan/{chart,harmonic_front,mod,wall_offsets}.rs` and `src/plan/harmonic_front/pocket.rs` under the spike, plus `section_dump.rs` for posted timing attribution. Updated `orientation.md` and added this report. The NixOS planner and leftover sources have no changes. No commit was created.
