# Faster entries, exits and retracts

Dec 3, 2026. Imported from the project's linking survey.

Most of our non-cutting time is not caution about collisions. It comes from slow vertical moves: descents, chip-clearing returns and ramps run at plunge feed through air we have already proved clear. Every CAM system surveyed rapids to a small height above local stock and only feeds the last millimetre or two. Doing the same, without touching any safety rule, should cut roughly a third to a half of non-cutting time on all three samples.

## Where the time goes today

Non-cutting time is a third to a half of the posted cycle, and the redesign has already removed most of the easy part on Bracket and Mold. Manifold is the open problem.

| Sample | Kernel cycle, exact-stop (s) | Kernel non-cutting (s) | Kernel entry (s) | Redesign non-cutting (s) | Redesign entry (s) |
| --- | --: | --: | --: | --: | --: |
| Bracket | 1,342.5 | 622.4 | 1.2 | 139.8 | about 0 |
| Mold | 1,712.6 | 537.1 | 255.1 | about 253 | 133.5 |
| Manifold | 2,601.6 | 844.8 | 417.4 | 888.5 | 154.0 |

Kernel numbers are from spike runs 14c and 20c; redesign non-cutting is the coordinator's Dec 3 figure; redesign entry is run 15d. Non-cutting means fed links plus rapids; entry (ramps and plunges) is counted separately.

What the shared linker does now (`chipwise-camcore/src/link`), with the adaptive settings from `chipwise-ops-prismatic/src/adaptive.rs`:

- **Descents are fed over the whole stroke** unless the entire vertical line is proved to be in air. Then it is one rapid. Otherwise every millimetre from the clearance surface down runs at plunge feed. A two-stage move (rapid to just above local stock, then feed) exists as `allow_rapids_inside_stock_bound`, but adaptive leaves it off. Hole cycles turn it on.
- **Withdrawals are fed at cutting feed** for the same reason, unless the withdrawal is proved to be in air.
- **Plunge and ramp feed is very low.** It is `rpm × chipload × 0.6` for adaptive, which is about a tenth to a fifth of cutting feed on a 3-flute end mill. Ramps run at that rate too.
- **Chip clearing withdraws fully** every 5 to 20 s of cutting in closed cavities: up to the clearance surface at cutting feed, then all the way back down at plunge feed (`in_piece.rs`, `chip_clearance`). In a deep cavity that is one withdrawal every 10 s, each costing a few seconds.
- **Stay-down links** are capped at 15 mm and must pass a disc inflated to R + R/120. The previous pass usually leaves about 0.38 mm of live stock inside that disc, so 171 of 172 pass ends on Bracket lifted.
- **Transfers go to the global clearance surface** (15 mm above stock on Bracket since rapid-safety), not to a height set by what is actually under the move.
- **The post exact-stops every link.** Cuts get `G64 P` blending; every link and reposition goes out under `G61`. CycleSplit times everything as exact-stop, which makes cycles look 38 to 50% longer than a blended replay (Bracket kernel 1,342 s exact-stop against 828 s blended; Manifold 2,602 s against 1,288 s).

The redesign spike already removed one large waste: kernel entries helixed down through pockets that were already cleared, at ramp feed. Starting each helix just above the live stock took Manifold entry time from 417 s to 154 s (run 15d).

## How others handle it

Nobody feeds through air they know is clear. Every system below rapids to a small height above local stock, feeds only the last bit, and keeps the tool down through cleared material when that is quicker than lifting.

| System | What it does | Evidence | Risk | Maps onto ours |
| --- | --- | --- | --- | --- |
| [FreeCAD Adaptive](https://github.com/FreeCAD/FreeCAD/blob/main/src/Mod/CAM/libarea/Adaptive.cpp) (open source) | Routes each stay-down link through the cleared area, bending around stock by splitting at the midpoint, up to 3× the straight distance (`keepToolDownDistRatio = 3`). Keeps one stepover of clearance from stock. Cleared links go out as G0 at cutting depth; only an unroutable link goes to clearance height. Links shorter than 2 stepovers may cut through stock if the cut is under 1.5× the target area. | Source read (`ResolveLinkPath`, `Adaptive.py`) | G0 at depth relies on the cleared-area model being right | Routed links in cleared area, with no fixed length cap. We do not want its cutting links (no fed contact). |
| [Fusion](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUIDE697A20E-3EA7-4149-B158-ACDFA61E136A.htm) | Stays down at cutting depth up to a maximum stay-down distance; optional small lift height while transferring; minimum retraction instead of full; "stay-down level" 0 to 100% trades planning time for fewer lifts; "allow rapid retract" | Help pages | Low; user-tuned | Our stay-down, min-lift and full-retract choices already match. Missing: rapid retract and choosing by time. |
| [Fusion high-feed mode](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID13C945A2-DA7D-42EA-BCDE-B873152A11B2.htm) | Can post rapids as G1 at a high feed so every move is a straight line | Help page and Autodesk blog | Dog-leg rapids on some controllers | LinuxCNC rapids already run straight. Keep G0; add a per-machine flag for other controllers. |
| [Mastercam Dynamic](https://blog.caminstructor.com/mastercam-dynamic-milling-part-3) | Stays down for moves shorter than a gap size; micro-lifts 0.13 to 0.25 mm off the floor with their own feed; retracts only when the move leaves the boundary or exceeds a distance | Training blog, [MMS article](https://mmsonline.com/articles/dynamic-motion-moves-past-old-boundaries) | Low | Micro-lift is a floor-skim. It helps only where the link crosses cleared floor, not uncut stock. |
| [VoluMill (GibbsCAM manual)](https://bu.edu/epic/files/2023/01/24_VoluMill.pdf) | Keeps the tool down and repositions at a "high feedrate" (the fastest non-rapid feed the machine can interpolate); rapids down to a plunge clearance just above the part, then feeds; ramp feed defaults to 50% of cutting feed; helix entry by default | Manual | Low | Two-stage descents; ramp feed much higher than ours |
| [PowerMill](https://help.autodesk.com/cloudhelp/2018/ENU/PWRM-ReferenceHelp/files/GUID-078FA612-B0F5-4251-9FD0-7271CEA5E5B6.htm) | Per link: first choice, second choice, default, each gouge-checked. **Incremental**: rapid from safe area to a small distance above the target, then plunge. **Skim**: travel just clear of the part, not at safe Z. Short and long links get different types by a distance threshold; constraints on distance, slope and angle; optional arc-fitted rapids | Reference help, GrabCAD tutorial | Low; every candidate is checked | The richest model. Its skim and incremental types are what we lack. Our ordered candidate list already fits its first/second/default pattern. |
| [NX](https://docs.plm.automation.siemens.com/data_services/resources/nx/11/nx_api/custom/en_US/nxopen_python_ref/NXOpen.CAM.NcmTransferTransferTypes.html) | Transfer types: clearance, previous plane, direct, lowest safe Z, blank plane, smooth. [Siemens KB](https://support.sw.siemens.com/en-US/okba/PL8006012/Machine-tool-makes-rapids-into-doglegs-that-are-not-seen-in-NX/index.html) warns rapids can dog-leg and suggests G1 at max feed | API enum, KB article | Dog-leg on some controls | "Previous plane" and "lowest safe Z" are local transfer heights |
| [Cimatron air motions](https://help.cimatron.com/en/2026/Parameters/Machine_Parameters/MachPar_Max_Feed.htm) | Either G0 to a safe Z checked against the whole bounding box, or G1 at max feed along the link, checked only along that route | Help page | Low | The same trade we make: a narrower check buys a lower path |
| [LinuxCNC](https://www.linuxcnc.org/docs/html/user/user-concepts.html) | `G64 P` blends corners within P; rapids obey the same path control; the manual warns to leave room on clearance moves under G64 | User manual | A blended rapid cuts the corner by up to P | Links can blend if their clearance check is widened by P |

## Research

The research agrees with practice: the big wins come from splitting air moves into rapid plus a short feed, and from timing that matches the real controller. Link routing and ordering give smaller, steady gains.

- **Split air moves (2025).** [Gunawan et al., Electronics 14(13) 2613](https://www.mdpi.com/2079-9292/14/13/2613) measured air time on a real mill. They split long air feeds (over 10 mm) into G00 plus a short G01, and fed short ones 50% faster. Air time fell by up to 73% and total time by 17 to 42% on aluminium test parts. This is recommendation 1 below.
- **Shortest link through cleared area.** FreeCAD's linker cites a Euclidean shortest-path method (DOI 10.1002/net.3230140304) as the planned replacement for its midpoint-split search. A visibility or funnel search in the cleared region, offset by R plus margin, gives the shortest stay-down route with an exact clearance proof.
- **Ordering for least air time.** [Castelino, D'Souza and Wright, J. Manuf. Systems 2003](https://www.sciencedirect.com/science/article/abs/pii/S0278612503900185) frame segment ordering as a generalised travelling-salesman problem. The Dec 2 survey already recommends exact ordering per level under about 12 regions, else greedy plus 2-opt, with link cost measured as motion time.
- **Retract trajectory shape.** [Machining time optimization by tool retraction trajectory control in 3-axis CNC](https://www.researchgate.net/publication/337087118_Machining_Time_Optimization_by_Tool_Retraction_Trajectory_Control_in_3_Axis_CNC) works on the same idea as arc-shaped links: overlap the lift, transfer and drop instead of stopping between them.
- **Our own measurement.** Run 20c replayed every kernel and spike path both exact-stop and blended. Blending cut non-cutting time by 15% on Bracket and 8 to 9% on Mold and Manifold, and total cycle by 38 to 50%. Under exact-stop, a 0.1 mm move costs as much stop time as a 100 mm one, so many short links look worse than they are.

Only the 2025 paper, the FreeCAD source and our run reports were read in full. The 2003 and retraction papers could not be opened (publisher pages refused); they are cited by title only.

## Ranked recommendations

Do 0 first: it costs a day and turns every range below into a measured number. Then 1 and 2 give the largest gains for the least risk, and neither loosens a safety rule. All ranges are non-cutting seconds saved per sample, against the redesign's current 139.8 / about 253 / 888.5 s.

| # | Change | Per-event saving (exact-stop) | Bracket | Mold | Manifold | Safety effect |
| --: | --- | --- | --: | --: | --: | --- |
| 0 | **Split CycleSplit by link kind**: direct, stay-down, minimum lift, full retract, chip clearing, entry descent, inter-level. Report count and seconds for each. | none; it is measurement | — | — | — | None |
| 1 | **Two-stage vertical moves.** Rapid down to 0.5 to 1 mm above the highest live stock under the tool column, feed only the rest. Withdraw at feed only while the flutes could touch stock, then rapid. Turn on the existing `allow_rapids_inside_stock_bound` breakpoint for adaptive, and use it in the new planner's descents. | 1.7 s per 25 mm fed descent; 0.35 s per fed withdrawal | 20–50 | 40–100 | 100–300 | Same sweep proofs; only the speed in proven air changes |
| 2 | **Fast chip clearing.** Keep the full withdrawal, but rapid up and rapid back down the column the tool just left, feeding only the last 1 mm. Make it off by default when air blast or flood coolant is set; no other system surveyed withdraws periodically during adaptive. | about 2.0 s per withdrawal (2.8 s now) | 0–30 | 60–160 | 60–160 | None: the column was just swept |
| 3 | **Route stay-down links through cleared area and choose by time.** Shortest route in the cleared region (offset by R plus margin), any length, compared with lift and full retract on motion time, as FreeCAD does with its 3× detour limit. Check the link against stock as it is when the link runs, not the inflated disc. | 0.05–0.15 s per avoided short lift; 0.6–1.0 s per avoided full retract | 10–30 | 10–40 | 60–250 | Same clearance proof; route only through certified clear area |
| 4 | **Local transfer height.** Within an operation, transfer at the highest stock, part or fixture under the swept route plus the safe distance (PowerMill skim, NX lowest safe Z). Keep the 15 mm global clearance for operation start, end and tool changes. | about 0.35 s per full retract | 15–40 | 20–60 | 30–140 | Same swept check over the actual route |
| 5 | **Blend links on the machine.** Post `G64 P` on links where the clearance check was widened by P (start at 0.5 mm), and prefer the existing `LiftProfile::Arc` shape. | Measured in run 20c: 8–15% of non-cutting | 15–20 | about 20 | about 70 | Clearance band includes the corner cut-off |
| 6 | **Blending-aware timing.** Add a LinuxCNC-like estimator (`G64 P`, per-axis limits, circular blends) beside exact-stop. Rank link choices and gate on it; keep exact-stop as the upper bound. | No machine gain; it fixes which link we pick | — | — | — | None |
| 7 | **Ramp feed and angle** (owner's call; it is a feeds choice). Ramp at 50% of cutting feed (VoluMill's default) instead of about 20%; 5° instead of 3° in aluminium (Helical Solutions suggests 3 to 10° for non-ferrous). Entry time, not non-cutting. | about 60% of helix time | about 0 | 60–90 entry | 70–100 entry | Higher tool load during entry |

**Combined estimate.** The gains overlap, so they do not add. With 0 to 6 in place, non-cutting falls to roughly 70–100 s on Bracket, 120–170 s on Mold and 450–650 s on Manifold. That clears the Manifold gate (845 s) with room. Item 7 takes another 60–100 s of entry time off Mold and Manifold.

**Assumptions.** Rapids 300 mm/s and 1,000 mm/s² per axis (CycleSplit). Plunge and ramp feed 714 mm/min (Manifold entries, run 15d). Cutting feed 2,400 mm/min (assumed). Withdrawal height 25 mm (15 mm clearance plus about 10 mm depth). Event counts are inferred from lift counts and cut time; item 0 replaces them with measured counts.

**Not recommended.** Links that cut to clear slivers: they caused wrong-direction cutting and break the no-fed-contact rule. Posting rapids as high-feed G1 on LinuxCNC: its rapids already run straight, so G1 only slows them. Smaller safety margins (R/120, safe distance, clearance): items 1 to 5 get the time back without them.

## Who owns each change

- **Adaptive redesign (new planner's links):** 0 for its own runs, 1 inside the planner's descents and re-entries, 3, and the arc shape in 5. These were sent to that thread on Dec 3.
- **Production linker, post and timing:** 1 in the shared linker for every strategy, 2, 4, the `G64 P` posting in 5, and 6.
- **Owner decision:** 7, because ramp feed and angle are a tooling choice, and whether chip clearing can default off when air blast or coolant is on.

## Sources

- [FreeCAD Adaptive.cpp](https://github.com/FreeCAD/FreeCAD/blob/main/src/Mod/CAM/libarea/Adaptive.cpp) and [Adaptive.py](https://github.com/FreeCAD/FreeCAD/blob/main/src/Mod/CAM/Path/Op/Adaptive.py), main branch, read Dec 3 2026
- Fusion: [Lift height and stay-down](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUIDE697A20E-3EA7-4149-B158-ACDFA61E136A.htm), [Stay-down distance](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID2E5ABA80-7240-4F1A-989C-2410C4A0CCE5.htm), [2D Adaptive reference](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUIDA73542E9-ED9C-4BD9-A87D-3A0ECA8BEB41.htm), [High feedrate mode](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID13C945A2-DA7D-42EA-BCDE-B873152A11B2.htm), [High feed vs rapid blog](https://www.autodesk.com/products/fusion-360/blog/high-feed-rate-vs-rapid-feed-rate-explained/)
- PowerMill: [Link types](https://help.autodesk.com/cloudhelp/2018/ENU/PWRM-ReferenceHelp/files/GUID-078FA612-B0F5-4251-9FD0-7271CEA5E5B6.htm), [Links strategy](https://help.autodesk.com/cloudhelp/2018/ENU/PWRM-ReferenceHelp/files/GUID-B9EC0DBF-8FE7-42D8-85AB-B85080ACBD45.htm), [Lead feed rates](https://help.autodesk.com/cloudhelp/2018/ENU/PWRM-ReferenceHelp/files/GUID-DF626C1A-ACEE-4FC5-AAAF-26ABFE947000.htm), [GrabCAD leads and links tutorial](https://grabcad.com/tutorials/tutorials-working-with-power-mill-part-v-toolpath-leads-and-links--2)
- NX: [Transfer types](https://docs.plm.automation.siemens.com/data_services/resources/nx/11/nx_api/custom/en_US/nxopen_python_ref/NXOpen.CAM.NcmTransferTransferTypes.html), [Dog-leg rapids KB](https://support.sw.siemens.com/en-US/okba/PL8006012/Machine-tool-makes-rapids-into-doglegs-that-are-not-seen-in-NX/index.html)
- Mastercam: [camInstructor dynamic milling part 3](https://blog.caminstructor.com/mastercam-dynamic-milling-part-3), [MMS, Dynamic motion](https://mmsonline.com/articles/dynamic-motion-moves-past-old-boundaries)
- VoluMill and Cimatron: [GibbsCAM VoluMill manual](https://bu.edu/epic/files/2023/01/24_VoluMill.pdf), [Cimatron VoluMill parameters](https://help.cimatron.com/en/2026/Parameters/machine_parameters/machine_parameters_volumill_parameters.htm), [Cimatron air motions](https://help.cimatron.com/en/2026/Parameters/Machine_Parameters/MachPar_Max_Feed.htm)
- LinuxCNC: [User concepts, trajectory control](https://www.linuxcnc.org/docs/html/user/user-concepts.html)
- Entry guidance: [Helical Solutions machining guidebook](https://mae.ufl.edu/designlab/Advanced%20Manufacturing/Helical_Machining_Guidebook.pdf), [CNC Cookbook helical ramp angle](https://www.cnccookbook.com/helical-interpolation-ramp-angle-calculator-best-ways-to-enter-a-cut)
- Papers: [Gunawan et al. 2025](https://www.mdpi.com/2079-9292/14/13/2613) (read), [Castelino et al. 2003](https://www.sciencedirect.com/science/article/abs/pii/S0278612503900185) (title only), [Retraction trajectory control](https://www.researchgate.net/publication/337087118_Machining_Time_Optimization_by_Tool_Retraction_Trajectory_Control_in_3_Axis_CNC) (title only)
- Chipwise: `crates/chipwise-camcore/src/link/` at main 24a3d9af; spike reports runs 14c, 15d, 17d, 18 and 20c on branch `claude/project-thread-8xhrlm`
