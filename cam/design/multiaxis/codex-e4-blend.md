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

## Chip evacuation

Closed planar roughing components qualify when their retaining part geometry encloses the tool station more than 2.5 cutter diameters above the cut level. The depth is measured to the rim in the setup axis. The incoming blank and a picked boundary cannot establish enclosure on their own. The `chip_clearance` operation option defaults to on for eligible components. Within each roughing piece it schedules a withdrawal at a checked cutting station after approximately `20 / (1 + depth / flute length)` seconds of commanded cutting time, bounded to 5–20 seconds. Normal links and repositioning still apply between pieces.

A fixed-axis flat cutter retracts along its axis to above both the rim and the incoming stock by at least the configured clearance. The return follows the same column at plunge feed. The immediately preceding horizontal cut establishes the cleared cutter footprint, assuming the preceding path runs in order and reaches the station. The linker checks the full stroke against the part and fixtures and checks the noncutting assembly against incoming stock. If a stroke cannot be certified, the linker can retry at a later station. Readback and verification cover the added moves through the normal posting path.

Readiness and the setup sheet identify the location, depth-to-diameter ratio and planned retract count. They identify M7 air blast for Air or Auto coolant when the selected post declares it. Clearing reduces the length of uninterrupted cutting and increases estimated cycle time. Actual evacuation depends on the cutter, material and machine setup.

## Rubbing and dwell

Default finishing asks the cutting-data solver to meet the modeled minimum chip thickness at the selected engagement. The solver can compensate for radial thinning and reduce spindle speed within the machine's operating range. Readiness uses the effective feed and speed, including authored overrides, and flags a feasible cut that still falls below the modeled minimum. Plastics outside profiles default to one full-depth finish circuit where the flute length permits it. An authored plastic spring pass produces a readiness warning because its nominal chip thickness is zero.

Toolpath validation requires positive feed and nondegenerate ramp motion. The TCP post omits linear blocks whose rounded endpoints coincide and rejects a feed that rounds to zero. A level lap following a descending helix clears remaining floor stock. Automatic drilling selects peck cycles for deep effective tip travel, including drill-point geometry and axial allowances. Plain G81 cycles carry no dwell word.
