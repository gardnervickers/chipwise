# E4 path blending

## Semantics and correctness

LinuxCNC G61 follows the programmed path and reaches each programmed point. G61.1 additionally stops at each segment end. G64 P permits a bounded deviation at junctions. G64 without a positive P provides no explicit bound. Q controls the naive CAM simplifier and defaults to P when omitted. Chipwise posts Q0 so the controller's blending consumes a single, explicit share of the budget. The decoder also reads positive Q, which requires a separate allowance for simplification. [LinuxCNC path control](https://linuxcnc.org/docs/stable/html/gcode/g-code.html#gcode:g64)

The bound assumes the documented LinuxCNC trajectory planner and fixed-axis Cartesian translation. The operation's tessellation, contact, orientation and fitting shares remain reserved. The post reserves part of its existing share for coordinate rounding and post chords, then limits P to the remaining share and the job's configured cap. A zero or unrepresentably small allowance selects exact path. The same applies to operations that require sharp intentional corners. Preserve the exact cycle and thread trajectories, including rigid tapping and thread milling, and keep probing, rapid clearance moves, rotary motion, splines and cutter compensation outside blending.

Readback checks the modal commands and their tolerances as well as the nominal geometry. Replay can use the nominal path if it carries the controller's deviation into the clearance and travel checks. At fixed orientation, the tool and holder translate by the same deviation as the tip. A nominal stock replay is an estimate of removed material. Its collision checks and the operation's dimensional tolerance must reserve the bounded deviation. The post falls back to exact path when it cannot establish clearance for the blend envelope. A checked program assumes the matching machine setup and controller, with the modal preamble executed before motion.

The last cut of a blended run terminates in G61, so blending can enter that cut without rounding into the following move. The clearance certificate includes both cuts at each blended junction. It reserves the rounding and blending margin against fixtures and the non-cutting assembly, including the original blank, and checks cutter penetration against the target after reserving tessellation error. Operations that lack such a certificate use G61. [LinuxCNC trajectory termination](https://github.com/LinuxCNC/linuxcnc/blob/2.9/src/emc/tp/tp.c)

## Availability and safeguards

Exact-path fallback keeps export available when a clearance query is inconclusive or the profile has moving machine bodies. The preamble sets G61 so a previously run program cannot leave this program in unbounded blending. Readback rejects an edited P or Q, an unexpected modal override, or P applied to a protected move.

## Operational improvements

Blending may preserve more feed on short adaptive and finishing segments. The jerk-limited estimate uses P in the enabled runs. This estimate depends on the supplied machine dynamics. Surface finish, rubbing and chip evacuation still require cutting evidence. The setup sheet records which path control the post actually used and the commanded P.
