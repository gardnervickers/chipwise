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

## TCP posts

Call `chipwise_post::tcp::post(&request, dialect, &options)` after
`chipwise_kinematics::lower`. Pass the same `MachineModel`, `Setup` and
`LowerOptions` used for lowering, the controller T and H assignments keyed
by canonical tool ID strings, operation display names, a G54–G59.3 work
offset and optional program comments. `tcp::lookup` and `tcp::registry`
expose the ID, display name, file extension and options JSON Schema.
The existing camlib `linuxcnc` entry point uses its own registry.

| ID | TCP activation | Orientation | Cancellation |
| --- | --- | --- | --- |
| `iso-tcp` | `G43.4 H7` | Physical rotary words, such as `A25 C405` | `G49` |
| `iso-tcp`, `orientation: "vector"` | `G43.5 H7` | Unit tool direction in work-frame `I J K` | `G49` |
| `linuxcnc-tcp` | `G43 H7`, then `M428` | Physical rotary words | `M429`, then `G49` |

For example, an ISO angle block could be `G1 X12 Y4 Z8 A25 C405 G94 F540`.
An ISO vector block could be `G1 X12 Y4 Z8 I0 J0.422618262 K0.906307787 G94 F540`.
In vector mode the control uses inverse kinematics. Readback fails if its
branch or winding differs from lowering. Angle mode preserves the
selected physical winding. A profile with XYZ only uses `G43 H7` and omits
rotary words and TCP activation commands.

The LinuxCNC defaults follow the sample `xyzac-trt` remaps. **M428 engages
TCP and M429 selects identity.** The initial M429 assumes identity is
the configuration's startup kinematics, as with `sparm=identityfirst`
in the sample. LinuxCNC runs `G43 H` in identity before the engagement
remap. Connect `motion.tooloffset.z` to the TCP module's tool-offset input.
[Sample INI](https://github.com/LinuxCNC/linuxcnc/blob/master/configs/sim/axis/vismach/5axis/table-rotary-tilting/xyzac-trt.ini),
[tool-length HAL connection](https://linuxcnc.org/docs/stable/html/motion/5-axis-kinematics.html#_tool_length_compensation).

- The current development branch (2.10) uses `G12.1 P1` for M428 and
  `G13.1` for M429. Those commands synchronize motion and the interpreter
  directly. [M428 remap](https://github.com/LinuxCNC/linuxcnc/blob/master/configs/sim/axis/vismach/5axis/table-rotary-tilting/remap_subs/428remap.ngc),
  [M429 remap](https://github.com/LinuxCNC/linuxcnc/blob/master/configs/sim/axis/vismach/5axis/table-rotary-tilting/remap_subs/429remap.ngc),
  [development switchkins manual](https://www.linuxcnc.org/docs/master/html/en/motion/switchkins.html).
- The 2.9 sample uses M68 to write an analog output connected to
  `motion.switchkins-type`, then `M66 E0 L0` to synchronize.
  [2.9 M428 remap](https://github.com/LinuxCNC/linuxcnc/blob/2.9/configs/sim/axis/vismach/5axis/table-rotary-tilting/remap_subs/428remap.ngc),
  [2.9 M429 remap](https://github.com/LinuxCNC/linuxcnc/blob/2.9/configs/sim/axis/vismach/5axis/table-rotary-tilting/remap_subs/429remap.ngc),
  [2.9 switchkins manual](https://linuxcnc.org/docs/2.9/html/motion/switchkins.html).

For other configurations, put the M words in the profile's `tcp.on` and
`tcp.off`, or use options such as `{"tcp_on_m": 151, "tcp_off_m": 152}`.
The returned `MachineConfig.tcp_m` contains that pair in engage/disengage
order.

Use omitted or zero `WRAPPED_ROTARY` for every installed rotary. The posted
angles can extend through multiple turns, including on a finite-travel
axis when the limits allow it. Rewinds retain the lowered retract, unwind
and approach in order. [LinuxCNC INI axis configuration](https://linuxcnc.org/docs/stable/html/config/ini-config.html#sub:axis-letter-section).

XYZ and arc centres are part-frame points on input. The post applies
`Setup::work_from_part` to those points and rotates arc normals and tool
directions into the programmed work frame. Gauge length and pivot
compensation are the controller kinematics' responsibility. Load the
selected work offset and length registers on the controller and establish
the starting pose and rotary turns. With a known `Setup::start_joints`,
lowering can generate a `Start` reposition. The post records M6 and
optional `g28: true` Z retracts as controller-managed motion, with the
arrival pose assumed at the start of the next lowered move. Verify the
controller's M6 arrival and any stored G28 route independently.

XYZ and arc centre words default to four decimals, overridable with
`linear_decimals` or the machine profile's `decimals` field. Physical
angles use at least four decimals and increase up to nine to fit the post
share at the largest supplied tool lever, or 50 mm if lowering options
are omitted. Tool vectors use nine decimals and feeds use six. The
format removes trailing decimal zeros and negative zero, and uses fixed
decimal notation. The post sets mm, absolute positioning, incremental
IJK arc offsets and exact path mode.

Linear feed remains canonical tip feed. G95 uses mm/rev and an active
spindle speed. Dialects without G95 convert to G94 and warn once per operation with
the number of converted blocks.
On a pure-angular G94 block the feed is the Euclidean length of the
unwrapped rotary delta in degrees divided by the lowered duration in
minutes. Readback checks nominal duration to the greater of 10 µs and
one part per million. Actual move times depend on controller rates and
acceleration. [LinuxCNC feed-rate semantics](https://linuxcnc.org/docs/devel/html/en/gcode/machining-center.html).

A stationary-rotary arc becomes G17, G18 or G19 with G2/G3 when the
transformed normal is within 10⁻⁷ radians of a supported principal
plane and the rounded centre, sweep and helix rise fit the budget.
Otherwise it becomes G1 chords. Stationary-rotary drilling and boring can
use G81, G82, G83, G73, G85 or G89 along a supported positive plane normal
if the rounded cycle expands to the planned legs and return levels.
The peck and chip-break strategies must match the interpreter's reentry
and lift. If rounding changes the peck count, the post uses the
expanded moves. ISO G84 requires declared rigid tapping and matching
pitch, spindle speed and feed. It returns synchronously to R, then a
separate rapid executes any remaining lowered clearance travel. A cycle without a matching
canned form uses its expanded feed and rapid legs with the planned
dwells. Synchronization and oriented spindle features require a dialect
that can express them. [LinuxCNC canned-cycle semantics](https://linuxcnc.org/docs/stable/html/gcode/g-code.html#gcode:g80-g89).

Every post runs independent G-code readback against the lowered intent.
The default 0.001 mm finishing share is split equally between rounding
and any chord approximation. Checks cover the tip path, axis deviation,
unwrapped joint coordinates, arc geometry, cycle legs, feed, rotary-only
timing, TCP state, active tool and register, modal spindle, coolant and stop commands,
and travel. Absolute linear
travel requires the measured work offset and gauge length. Rotary travel
is checked using the installed joint limits. The output includes checks,
warnings, tool-change lines, physical ranges by lowered item and move,
and decoded segment attribution for Lab and simulator consumers. Use
`tcp::verify_text` for a line-preserving edited program or mutation.

To add a dialect, implement `tcp::Dialect` and register it alongside the
two built-ins. The descriptor gives the core the address, precision, feed,
arc, cycle and block capabilities. The implementation chooses its
controller switch and tool-length sequence and can read dialect-owned
settings from `Options::controller`. A controller using a new grammar
also needs an independent interpreter adapter.
