# Marcus Webb shop trial · Delrin manifold

**FAIL. I posted both LinuxCNC programs and would hold them from the mill.** The top outside profile uses the finished wall as its ramp and pulls straight up along the wall, despite the 4 mm arc lead settings recorded on the setup sheet. I could not get an alternate full-depth route to pass the Workbench’s link check.

## What ran in the Workbench

I imported the supplied STEP and selected Acetal / Delrin (POM), Generic LinuxCNC mill, the LinuxCNC post, and M8 flood to clear chips. The job uses a 104 × 74 × 42 mm blank and two vise setups with 6.3 mm of grip. Setup 1 uses G54 on the blank. Setup 2 uses G55 after a 180° flip about X, with soft jaws and Z0 on the stock face now up. Its XY datum is the original blank corner. The 28 operations include adaptive pocket roughing, finishing, drilling, helical boring, thread milling and outside profiling. I played the simulation, reviewed the stock and coverage, corrected the paths described below, and exported revision 16. [Machine](screens/02-machine.png) · [Vise](screens/03-vise.png) · [Revised simulation](screens/19-revised-simulation.png) · [End stock](screens/20-revised-simulation-end.png)

## Control-side review

- **Outside profile.** Revision 16 lists 4 mm arc leads and 5,000 mm/min finish feed. The program ramps on the final-size contour at F800 down to Z−34.7, cuts the level loop at F4493.315747, then lifts at fixed XY. The ramp engages the finish surface ahead of the full-depth loop and the lift keeps the cutter on that surface. I would require an off-wall entry and exit with one full-depth finish cut and a sheet that reports the posted feed. [G-code lines 147379–147395](manifold-setup1-2.ngc#L147379) · [Setup sheet lines 226–234](manifold-setup-sheet-3.txt#L226) · [Arc settings](screens/15-profile-tuned.png)
- **Feeds, chip clearing and finish passes.** Main adaptive cuts call for about 10,150 or 16,668 rpm and 5,000 mm/min. The deep cavity check showed six full chip-clearing retracts with fed returns. I found no programmed dwell cycles or optional stops in either program. Removing redundant wall contours produced single-depth, springless cuts on the tested Z−7 shoulder, Z−23 walls and bottom walls. The Z−16 direct finish triggered an incoming-stock warning, so I restored two radial pre-clearing contours ahead of its final contour at the same depth. Its spring-pass setting remains zero. I could confirm the programmed motions and feeds. Rubbing and chip evacuation under load remain unverified. [Coverage and chip clearing](screens/18-recheck-coverage.png) · [Z−16 warning](screens/16-finish-stock-warning.png) · [Z−16 program lines 147243–147285](manifold-setup1-2.ngc#L147243) · [Bottom final contour lines 23757–23774](manifold-setup2-2.ngc#L23757)
- **Offsets, tools and coolant.** G54 at top program line 14 and G55 at bottom program line 13 agree with the sheet. All 22 M6 calls pair the selected tool with the same-numbered G43 H offset. Both files command M8 and end with M5 M9 and M2. Coolant is modal across intermediate M6 calls. Before any run I would check actual jaw clearance and G55 touch-off, tool lengths and stickout, and how this control’s M6 handles spindle, coolant and clearance. [Top header](manifold-setup1-2.ngc#L14) · [Bottom header](manifold-setup2-2.ngc#L13) · [Flip instructions](manifold-setup-sheet-3.txt#L245)
- **Readiness.** Workbench disclosed 13 roughing-only features: eight blends, a boss, two pockets and two section recesses. The setup sheet says **POSTED — PART INCOMPLETE**. Its readback pass is scoped to motion translation. The panel’s “Nothing blocks posting” means it can generate the files. I found no claim that the incomplete job was ready to run. Any future release needs the 13 features finished or an agreed roughing-only scope. [Coverage](screens/18-recheck-coverage.png) · [Posted sheet](screens/22-revised-setup-sheet.png)

## Struggles

- **Blocker.** The outside-profile arc settings persisted but the posted motion did not follow them. The separate Finish walls workaround was rejected with “No clear approach to the cut.” I removed the trial operation. [Alternate verification](screens/32-alternate-verification.png) · [Restored job](screens/33-restored-trial-state.png)
- **Major.** The original wall strategy made redundant passes on already-cleared stock. I removed the extra passes where verification allowed and restored pre-clearing on the Z−16 wall when the direct approach failed. [Original bottom program lines 23775–23785](manifold-setup2.ngc#L23775) · [Z−16 warning](screens/16-finish-stock-warning.png)
- **Minor.** The toolpath tree shifted during planning, so I checked the selected settings heading before editing. The post panel kept “Not ready to post yet” alongside “Downloaded 3 files.” I checked status on the generated sheet. [Trial log](log.md) · [Post panel](screens/21-revised-post.png)

## Downloads

| Version | Programs | Setup sheet | Saved job |
| --- | --- | --- | --- |
| Revised, rev 16 | [Setup 1](manifold-setup1-2.ngc), [Setup 2](manifold-setup2-2.ngc) | [HTML](manifold-setup-sheet-2.html), [text](manifold-setup-sheet-3.txt) | [JSON](manifold.chipwise-2.json) |
| Initial, rev 4 | [Setup 1](manifold-setup1.ngc), [Setup 2](manifold-setup2.ngc) | [HTML](manifold-setup-sheet.html), [text](manifold-setup-sheet-2.txt) | [JSON](manifold.chipwise.json) |
| Pre-post preview | — | [Draft text](manifold-setup-sheet.txt) | — |

The extra filename suffixes preserve the earlier downloads. The programs are intact as downloaded.

```text
VERDICT: FAIL
MISSING FEATURES: none
FALSE READY: no
EVIDENCE: none
```
