# Chipwise postprocessors

The planner hands the registry an ordered `Program` for each setup. It contains absolute millimetre coordinates, tool and work offset assignments, spindle and coolant events, and operation motion ranges. The caller clears plan and simulation errors before requesting export.

## LinuxCNC

The `linuxcnc` post emits `.ngc` and follows camlib's LinuxCNC dialect, using camlib's native motion decoder and circular word selection. Output defaults to `units: "mm"` (G21). Select `units: "inch"` for G20. The post emits spindle speeds in whole RPM, feeds in whole mm/min or up to one decimal place in inch/min, and coordinates with up to four decimal places. When nearest rounding of an F or S word crosses a machine limit, the post rounds toward the allowed range. The post reads back the emitted motion blocks, compares the decoded path and rates with the expected geometry and rounded rates, and checks nominal axis spans when the machine profile supplies travel. An arc that cannot pass readback can become feed moves whose chord deviation and rounding fit the same geometric budget. Plain drill cycles use G81 when controller expansion matches the planned moves. Other drilling moves and dwell events are emitted explicitly.

Program name and number are optional comments. `work_offset` selects G54 through G59.3 for the setup. Apply `safe_z_mm` and `retract_mm` when planning so verification sees the resulting moves. `safe_z_mm` is a minimum clearance in work coordinates. `retract_mm` is a clearance above stock.

The default `machine` tool-change policy emits `T`, `M6` and `G43 H`. `preloaded` supports a single stationary tool assignment and emits `G43 H`. Select the matching tool and position it at the planned starting pose before running a preloaded program. Set `coolant` to `flood` for M8, `mist` for M7, or `off`. For `air`, select the mapping wired in the machine's HAL configuration. Use `air_via_m7: true` for the mist relay with M7/M9, or set `air_output` to a digital output pin for M64/M65. LinuxCNC documents its [G-code dialect](https://linuxcnc.org/docs/html/gcode/g-code.html) and [M-code behavior](https://linuxcnc.org/docs/stable/html/gcode/m-code.html).

The default `g28: true` adds `G91 G28 Z0` followed by `G90` before every M6, including the first tool load. Set `g28: false` when the controller's M6 procedure supplies the retract. Establish a safe stored G28 Z position and clearance route on the controller before running a program with this option. CAM checks the retract syntax and the cutting motions from the declared post-change pose. The G28 and M6 travel depend on the controller configuration. Consecutive operations using the same tool and length register retain the spindle and coolant state across a stationary handoff. An S word updates a changed speed, and a coolant command switches modes when needed.

The bundled `generic-mill` models a 12-pocket carousel and an eight-second tool change for estimates. Its programs use the standard LinuxCNC T/M6 sequence. On a machine with hand-loaded tools, LinuxCNC's configured M6 procedure provides the operator prompt.

Readback checks nominal work-coordinate motion. The controller's actual work offsets, starting pose, tool-length entries, M6 route, and digital-output mapping require machine verification. Rigid tapping uses G33.1 with a rounded pitch word. Floating-holder tapping uses G84 with feed calculated from the posted RPM and planned pitch before feed rounding.

## Add a post

Create a module in `src/` and implement `Postprocessor`. Give it a unique string ID, display name and file extension. Return a JSON Schema object for its options and emit a `PostedProgram` from the ordered events. Posts can scope the shared options through their schema. Return an error for unsupported commands or when readback checks fail. Add a single `module::PostType` entry to the `posts!` list in `src/lib.rs`. The API and CLI discover it through the registry.
