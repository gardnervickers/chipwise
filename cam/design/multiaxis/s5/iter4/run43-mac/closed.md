# S5 run 43 · Early and late L11 entry replay

**Drop the scheduling trial.** Both planners refuse all eight kernel entries on their 42.06% stock snapshots. Five starts are already buried, accounting for 11.443 of the cohort's 16.752 mm² (68.3%). The remaining three have removal-free access and exhaust the continuous cut proof. Access improves at arrival. The result gives no early-certifiable cohort to schedule sooner.

## Cohort and stock clocks

The cohort contains every contiguous kernel floor stroke whose **first new Run 41 mask cell** is reached from 42% through 50% of frozen kernel floor cut length. It includes the run beginning at 38.83%, which first touches the mask at 42.0587%. It excludes later strokes whose in-mask contact starts after 50%. Areas are disjoint R/64 first-removal cells in the eight selected runs on the kernel's own chronological stock. Each test replays the complete original floor stroke through its last chord.

Wavefront uses the frozen default tape with bites and link choice off. Tracker Auto uses the Run 42 tape from 05f3081f, with `S5_LEVEL_TRACK=1 S5_LEVEL_FAMILY=auto S5_LEVEL_BRIDGES=1 S5_LINK_CHOICE=1` and the archived Auto L0–L10 prefix. Both 42.06% snapshots stop at the kernel's first-mask-contact fraction of their own level cut length. Each arrival snapshot stops just before its own first live contact with the fixed mask. The exact contact fraction is computed on the archived chord. The measured stock neck at these four clocks is 12.375 mm against the 12 mm cutter.

| Tape | Early cut clock | Arrival cut clock | Complete floor cut length |
| --- | ---: | ---: | ---: |
| Wavefront default | 42.0587% · 2,097.792 mm | 87.2012% · 4,349.396 mm | 4,987.770 mm |
| Tracker Auto | 42.0587% · 2,299.243 mm | 91.8011% · 5,018.533 mm | 5,466.746 mm |

## Certificate replay

The observer restores chronological stock and uses the Run 38c chooser from the frozen cut cursor. It checks the start's centre and protected clearance, tries stay-down, and uses the same certified full-lift fallback as the bite API. A reached stroke then checks every original chord against the legal centre domain, protected clearance and the Run 39 continuous proof in climb at the 50.130296° normal ceiling. There is no finishing allowance. A complete pass would carry its sweeps forward. Failed strokes add no stock stamps. A second replay resets to the same snapshot for every stroke. All rows agree because no complete stroke certifies.

I also run the cutting checks independently of access. That diagnostic distinguishes an unavailable entry from the cut proof's own limit. In all four states the cut-only replay exhausts the deterministic proof budget on all eight original strokes. Budget exhaustion leaves load and climb unresolved on the refused chord.

| Stock state | Fully certified, strokes / mm² | First refusal reach, strokes / mm² | First refusal proof budget, strokes / mm² | Reaches found |
| --- | ---: | ---: | ---: | --- |
| Wavefront 42.06% | 0 / 0 | 5 / 11.443 | 3 / 5.309 | 1 stay-down, 2 full lifts |
| Tracker 42.06% | 0 / 0 | 5 / 11.443 | 3 / 5.309 | 3 full lifts |
| Wavefront arrival | 0 / 0 | 0 / 0 | 8 / 16.752 | 5 stay-down, 3 full lifts |
| Tracker arrival | 0 / 0 | 2 / 6.381 | 6 / 10.371 | 3 stay-down, 3 full lifts |

### First failing check on each stroke

**R** is a refusal of removal-free reach, followed by straight cursor-to-start distance and live stock in the start disc. Every R row also has blocked nominal axial access. **P** is a continuous-proof budget refusal, followed by the frozen kernel chord index and the travel band that exhausted it. Nineteen-band chords spend **1,187,500** checks. The 12-band chord spends **750,000**. Whole-stroke certification fails in every cell of the table.

| Kernel stroke chords | First new cell at cut % | Kernel area, mm² | Wavefront early | Tracker early | Wavefront arrival | Tracker arrival |
| --- | ---: | ---: | --- | --- | --- | --- |
| 867–937 | 42.0587 | 0.070 | P 895 · 12/19 | P 899 · 1/19 | P 934 · 6/12 | P 931 · 19/19 |
| 939–949 | 42.5278 | 0.563 | R 35.18 mm · 113.086 mm² | R 18.28 mm · 113.086 mm² | P 948 · 7/19 | P 945 · 9/19 |
| 951–960 | 42.9015 | 1.169 | R 37.72 mm · 113.086 mm² | R 21.71 mm · 113.086 mm² | P 958 · 6/19 | P 954 · 12/19 |
| 964–1018 | 45.4033 | 2.338 | P 975 · 17/19 | P 978 · 7/19 | P 1016 · 2/19 | P 1011 · 11/19 |
| 1020–1029 | 45.7318 | 3.217 | R 38.31 mm · 113.086 mm² | R 24.03 mm · 113.086 mm² | P 1025 · 13/19 | R 40.95 mm · 0.148 mm² |
| 1033–1089 | 48.4055 | 2.900 | P 1045 · 16/19 | P 1041 · 8/19 | P 1086 · 17/19 | P 1080 · 9/19 |
| 1091–1102 | 48.9014 | 3.331 | R 33.36 mm · 113.086 mm² | R 20.64 mm · 113.086 mm² | P 1097 · 19/19 | P 1091 · 15/19 |
| 1104–1112 | 49.2094 | 3.164 | R 39.21 mm · 113.086 mm² | R 27.12 mm · 113.086 mm² | P 1105 · 18/19 | R 37.78 mm · 26.441 mm² |

The five early reach refusals also exhaust the independent cut proof in the first band of their first chord on both tapes. The three reachable early strokes exhaust the proof upstream of first mask contact. No earlier legal-domain or protected-clearance failure preceded the reported stops. Later unvisited chords are outside that result. [Per-stroke certificate receipts](/private/tmp/s5-run43/receipts) · [Cohort and stock clocks](/private/tmp/s5-run43/cohort.json)

## Entry side

The kernel enters the **north end from the west**. Its first-contact cutter centres run from X48.08–50.59 and Y61.33–69.62 mm. The first removed target cells are farther east. Five runs start directly on the northwest bank around X33.83–40.30 and Y61.17–67.95 mm. The other three start farther upstream and reach the same north-side approach.

I intersected the true-radius start and first-contact disc unions with replayed live stock, counting overlap once. The planar capsule contours use 64 subdivisions per quadrant. The unions are geometric context for the native certificate checks.

| Stock state | Live area in the five northwest start discs' union, mm² | Live area in the eight first-contact discs' union, mm² |
| --- | ---: | ---: |
| Wavefront 42.06% | 255.560 / 255.560 | 219.047 / 219.047 |
| Tracker 42.06% | 255.560 / 255.560 | 219.047 / 219.047 |
| Wavefront arrival | 0.000 / 255.560 | 21.603 / 219.047 |
| Tracker arrival | 26.441 / 255.560 | 83.562 / 219.047 |

Wavefront opens the entire northwest starting bank before its own arrival. Tracker clears most of it, leaving one start with 0.090 mm radial overlap and another with 3.256 mm. This local removal changes access while the measured neck remains 12.375 mm. [Stock and area measurements](/private/tmp/s5-run43/measurements.json)

![Kernel entry strokes over the early and arrival stock](mold-l11-entry-at-early-and-arrival.png)

## Decision and scope

The early cohort fails **8/8 strokes and 100% of area on each planner**. Reach alone excludes **5/8 and 68.3%** before the proof budget is considered. The requested pending-component scheduling trial therefore stops here. L12 had no trial. The measurements leave open whether a different earlier cut could create the missing bank. They rule out the proposed trial's prerequisite that these frozen kernel entries already certify on the 42.06% stock.

Only this report, its one PNG and `order43.DONE` are worktree additions. Observation code stayed in scratch. Build and replay jobs were serial under `nice -n 15`, Cargo four jobs, four test threads and one Rayon thread. Planner, flags, production files and the detached tracker worktree were unchanged. No commit, full-sample gate, coupon matrix or parity run was made.
