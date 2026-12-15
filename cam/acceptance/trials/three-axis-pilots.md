# Three-axis pilot results

These are development runs on the [external collection](real-parts.md). Each operator used only the visible workbench with a blank job. They could orbit, inspect, hover and undo. They received a second brief after the first save. Repeated parts test whether a fresh operator can find a solution after a change. They give no estimate of success on unfamiliar parts or of human task time.

## What to compare

1. Check both saved jobs against the briefs. Confirm the selected body, stock, orientation, tools, allowance, requested depths and any deliberately deferred features. Note any workaround the operator needed.
2. Measure the emitted motion. Compare the lowest cutting plane and the entry and exit paths with the request in the setup frame. A view from above can look identical for two different final depths.
3. Check replay against independent geometric witnesses. Sample the middle of a region as well as its perimeter. On a through feature, include sections near the exit. On a seat, sample above and below the shoulder. Verify that untouched features stay unchanged across the revision.
4. Compare cycle time and local path behavior only for equivalent work. Report omissions, warnings and unknowns separately. A saved job or a favorable operator verdict alone does not establish a pass.

## Cases worth replaying

| Case | Change and observation | Check |
| --- | --- | --- |
| NIST/MTC plate | Keep every through opening and defer only the two high-X countersinks. The simulated cycle fell from 759.24 to 729.34 s. | The 16 pilots, three slots and lobed opening all passed the interior opening test on both saves. Of 27,714 interior surface samples, 272 exceeded the model by over 0.05 mm after the edit, all on the deferred mouths. None were low by that threshold. |
| RoboParty link RB000176 | Cut the pilots from one side. On the flip, leave 0.15 mm per seat wall and add an independent finish operation without changing the pilot setup. | At 12 directions per seat the rough radius was 9.3515–9.3544 mm, the finished radius 9.5015–9.5044 mm and the bore below the shoulder 8.4985–8.5074 mm. The through holes looked open even when the original helical cycle ignored an explicit 0.2 mm exit. Check the actual tool plane separately. |
| RoboParty flange RB000154 | Approach along model +Y, machine six local holes and recesses, then omit just the recesses. | Use the original STEP cylinder axes, transformed to setup coordinates, to sample the shoulders and pilots. The far end of the whole part is an incorrect depth datum for these local features. |
| Multi-feature model 10 | Compare a small cutter throughout with a larger rougher followed by the same smaller cutter. | Keep island tops, low floors, unreachable corners and residual material in view. A higher in-cut percentage alone picked the slower plan. |

In the link trial, finishing both seat walls at full depth with 0.15 mm of incoming radial stock took 20.63 s. The first loop ran along the rough wall without advancing into that stock. Starting with a positive radial increment brought the time to 12.05 s for the same pair of seats. A separate spring pass remains optional. On this part the 0.15 mm and zero starting allowances now give identical finish motion because both fit in one increment. For a larger allowance, check the spacing of every pass as well as the final wall.

A second operator used a 10 mm cutter for the link. Both seat walls were split at STEP seams. The original save looked complete in a coarse section, but the emitted arcs covered only 180° on each seat. At Z−4 the stock radius still fell to 9.3481 mm in the missed region. The picker now shows the patch angle and asks for the selected extent or the full 360° when the remaining faces form a known complete group. Repeating the change from the first save produced 360° on both walls, with the same pilot motion. The wall cut took 10.80 s versus 7.82 s for the incomplete pair. Explicitly choosing the partial extent retained the original saved job.

In the flange trial each small cylinder starts 3.5 mm below the mouth and extends another 4 mm. With 0.3 mm of break-through, the full drill diameter reaches 7.8 mm from the rim and the drill tip reaches 8.852 mm. These are different dimensions. Recheck the pilot depth after removing the counterbore operation.

The NIST surface check uses a 256 × 156 grid projected from above and excludes off-model locations and boundary neighborhoods. The openings check compares through regions separately. These samples can miss thin features. Stock sections are simulated witnesses, not dimensional metrology.

## Reading the motion review

The [offline review](README.md#offline-motion-review) measures first removal on posted replay and reports suspected short returns for inspection. It has no role in planning or posting. On model 10 the two plans removed about 33 cm³ each.

| Cutter sequence | Simulated cycle | Time removing stock | Volume per cycle minute | Continuous runs | Reversals | Returns to inspect |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 3 mm | 150.1 min | 80.2% | 218.5 mm³ | 3,931 | 48 | 5 |
| 8 mm then 3 mm | 51.6 min | 71.3% | 639.3 mm³ | 2,097 | 48 | 2 |

The faster sequence reduced cycle time by about 66%. It spent a smaller fraction of its cycle removing material, but removed almost three times as much per minute. Both sequences left four of 28,844 lower-floor sample points high in inaccessible regions. The samples do not prove identical surfaces.

With the same faster program replayed on a finer grid, the fraction changed from 71.3% to 71.6% and the time-weighted median run from 2.25 to 2.29 s. The count rose from 2,097 to 2,304. Compare counts at common pitch. On the plate, 30 reversals occurred on entry or exit and none triggered the short-return heuristic.

For a local cross-check, replace each suspect return by its chord **only in a separate numerical experiment**. Compare the planar swept footprints of the upright flat end at two heights and grid pitches of 0.04, 0.02 and 0.01 mm. The two candidate returns each took 0.421 s and showed no loss of sampled coverage. A nearby 174° turn did remove additional material, about 0.047 mm² at the finest pitch, and the heuristic kept it out of the suspect list. These probes cannot establish the intent of a path, the clearance of a replacement or a physical surface finish.
