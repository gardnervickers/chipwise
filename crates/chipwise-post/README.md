# Chipwise postprocessors

The post accepts canonical toolpaths lowered into an ordered setup program.
Tool, work offset, and mounting data accompany the motion.

## TCP posts

Call `chipwise_post::tcp::post(&request, dialect, &options)` after
`chipwise_kinematics::lower`. Pass the same `MachineModel`, `Setup` and
`LowerOptions` used for lowering, the controller T and H assignments keyed
by canonical tool ID strings, operation display names, a G54–G59.3 work
offset and optional program comments. `tcp::lookup` and `tcp::registry`
expose the ID, display name, file extension and options JSON Schema.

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

On a rotary table without head axes the STEP app uses the job's stored
G28 policy, enabled by default. It requires the stored Z and the M6
arrival to clear the setup with the longest tool. The tool change itself
has no modeled travel time.

On a table-only machine the app bounds the stock and fixture sweep in
machine-aligned work coordinates. For a round blank on one rotary, the
envelope includes the bar radius plus the sweep of its centreline. The
setup still includes every obstacle and its required margin. The outgoing
tool retracts above that sweep. The new tool indexes directly at the tool-change position, takes
length compensation and moves to clearance Z, then XY, before engaging
TCP and descending. Both Z and XY commands are checked even if nominal
readback would omit them as zero-length moves. The last tool retracts
above the same sweep before TCP cancellation. Shutdown holds the last rotary
coordinates, including any accumulated winding.
Same-tool turns use checked rapid segments with the carriage endpoints at
constant height. Under TCP their part-frame Z words can vary as the table
turns. A pivot post can write one rotary G0 for consecutive equal-angle
steps when the carriage stays put, the address is unwrapped and each
step fits the rapid chord tolerance. All contributing moves map to that
line. Readback compares each interval of the decoded turn against the
corresponding lowered chord.

The setup tool list follows first use. For fixed XYZ setups with a
checked entry plane, the final operation withdraws vertically to at least
that plane before shutdown. This is a setup move and leaves each operation's
own retract height unchanged. The post does not choose a machine home.
The LinuxCNC posts keep M2. [LinuxCNC documents M30](https://linuxcnc.org/docs/stable/html/gcode/m-code.html)
as also exchanging pallet shuttles.

XYZ and arc centre words default to four decimals, overridable with
`linear_decimals` or the machine profile's `decimals` field. Physical
angles use at least four decimals and increase up to nine to fit the post
share at the largest supplied tool lever, or 50 mm if lowering options
are omitted. Tool vectors use nine decimals. Ordinary spindle speeds and
linear G94 feeds round to whole units at 100 or more. Lower values keep
at least three significant digits, subject to the dialect's six-place
limit. Spindle speeds retain full precision when a program includes
per-revolution feeds or rigid tapping. Timed rotary feeds, G93, G95,
synchronized feeds and joint rate limits retain their precision. The
format removes trailing decimal zeros and negative zero, and uses fixed
decimal notation. The post sets mm, absolute positioning, incremental
IJK arc offsets and exact path mode.

The canonical linear feed requests a tool-tip speed. Both TCP dialects
default to `feed_limit: "clamp"`. The post traces independently decoded
block geometry after coordinate rounding and limits each F word by the
profile's joint velocities. A reduced feed is rounded down to the dialect's
feed grid. For canned cycles the limit applies to all fed legs in the
block. A synchronized tap that needs a lower feed requires lowering the
spindle speed while retaining the specified thread pitch. XYZ output uses
the ordinary G94 rounding above. Repeated G94 and unchanged F words
are removed after limiting and before final readback. The first feed of
each operation remains explicit.

Set `feed_limit: "warn"` to retain the original feed words and collect
`Posted::joint_velocity_warnings`, with a line, joint, requested velocity,
and limit. G95 uses feed per revolution and an active spindle speed.
Dialects without G95 convert to G94 and warn once per operation with the
number of converted blocks. On a pure-angular G94 block, the feed is the
Euclidean rotary delta in degrees divided by the velocity-only duration
in minutes. Readback verifies the resulting nominal duration. Achievable
duration also accounts for exact-stop acceleration.
[LinuxCNC feed-rate semantics](https://linuxcnc.org/docs/devel/html/en/gcode/machining-center.html).

A stationary-rotary arc becomes G17, G18 or G19 with G2/G3 when the
transformed normal is within 10⁻⁷ radians of a supported principal
plane and the rounded centre, sweep and helix rise fit the budget.
Otherwise it becomes G1 chords. Stationary-rotary drilling and boring can
use G81, G82, G83, G73, G85 or G89 along a supported positive plane normal
if the rounded cycle expands to the planned legs and return levels.
G81 holes at a common R, depth and return level can share one cycle
activation and cancellation. The post compares the entire modal group
with the lowered legs and retains the NC line of each hole.
The peck and chip-break strategies must match the interpreter's reentry
and lift. If rounding changes the peck count, the post uses the
expanded moves. ISO G84 and LinuxCNC G33.1 require declared rigid tapping
and matching pitch, spindle speed and feed. LinuxCNC G33.1 uses explicit
positioning for vertical tapping with TCP inactive. Both return
synchronously to R, then a separate rapid executes any remaining
clearance travel. Readback models nominal synchronized travel and reports
the controller-dependent reversal overtravel for G33.1. A cycle without a
matching canned form uses its expanded feed and rapid legs with the planned
dwells. Synchronization and oriented spindle features require a dialect
that can express them. [LinuxCNC cycle semantics](https://linuxcnc.org/docs/stable/html/gcode/g-code.html#gcode:g80-g89).

A machine profile can set `canned_cycles: false` to use expanded moves
where the controller lacks canned cycles. LinuxCNC G33.1 remains available
for compatible profiles that declare `rigid_tapping: true`.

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

## Controllers without TCP

`linuxcnc-pivot` posts the same lowered motion for a controller with identity
kinematics (`trivkins`) and unwrapped rotary coordinates, which is how most
4-axis machines are set up. The controller does no pivot compensation, so the
post applies the profile's kinematics itself. `iso-pivot` is the same for a
generic ISO control.

Pivot math is a bridge for a fourth axis whose controller has no TCP. A
machine with two rotaries posts with TCP only: the pivot posts refuse it, and
so does a TCP post when its profile declares no `tcp` codes.

| ID | Tool length | Linear words | Rotary words | Feed on turning blocks |
| --- | --- | --- | --- | --- |
| `linuxcnc-pivot` | `G43 H7`, cancelled by `G49` | Where the axes must be, in the work frame, for the tip to sit on the turned part | Physical unwrapped degrees, such as `A405` | `G93`, with `F` in reciprocal minutes |

For example, `G1 X7.5128 Y-6.2029 Z11.1767 A-18.0659 G93 F582.030723`.

- **Chords.** Linear axis motion does not keep the tip on a straight line
  across a turning part. A turning move is split into equal blocks whose
  deviation from the lowered path is at most half the post share of the
  tolerance budget for feeds, and 0.05 mm for rapids. The bound is
  `(w² r + 2 w v) / 8` for angular travel `w`, tip travel `v` and distance
  `r` from the pivot, plus the tool lever when the rotary carries the tool.
  Readback recomputes it for every block.
- **Feed.** A block that turns a rotary uses inverse time. Its rounded carriage
  and rotary words bound tip speed relative to the work. The post limits
  peak speed by the requested feed and respects the lowered time and joint
  limits. Replay recovers the cruise speed from the block time using the
  same exact-stop acceleration. It still checks the resulting tip speed
  against the planned feed independently. The acceleration profile is a
  simulation assumption. LinuxCNC 2.9
  [converts G93 to a feed request](https://github.com/LinuxCNC/linuxcnc/blob/2.9/src/emc/rs274ngc/interp_inverse.cc)
  and applies acceleration in its trajectory planner. Summing the commanded
  times can therefore understate controller time.
  A block with the rotaries still keeps `G94` and the canonical
  feed because the programmed path then has the tip's own length.
- **Continuous table cuts.** The [LinuxCNC 2.9 trajectory planner](https://github.com/LinuxCNC/linuxcnc/blob/2.9/src/emc/tp/tp.c)
  excludes rotary moves from its tangent optimization. Under explicit
  `G61` the LinuxCNC pivot post may write consecutive cuts on an unwrapped
  table as one G93 line when every rounded joint increment is identical.
  The line visits every original point at equal progress intervals. Each
  interval must pass its own chord and readback checks. The slowest
  interval limits peak progress. A feed change, event, reversal or even a
  one-tick change in a joint increment ends the run. Every remaining G93
  block keeps its own acceleration and deceleration. No such joining is
  assumed under `G61.1` or an unspecified startup mode.
- **Arcs and cycles.** At a fixed rotary index the post maps the arc or
  helix into carriage coordinates. If the result fits a principal plane
  and the rounded geometry meets the post budget, it keeps `G2`/`G3`.
  Readback checks the directed curve against the lowered tip path and
  checks physical travel along its interior. Other curves use checked
  chords. Canned cycles are written as their expanded moves.
- **Rotary precision.** Rounding a table index moves distant cuts farther
  than cuts close to the axis. The post budgets for the entire curve,
  including intermediate turns of a helix. For a head the lever runs
  from the pivot to the tool tip. A later cut can require more digits
  on an earlier index, so the whole program shares one rotary precision.
  Hosts caching operations must include `StretchKey::rotary_decimals`.
- **Not available.** Vector orientation, native splines, wear compensation on
  rotary programs and path blending.

Any profile with one rotary can be posted this way. One that declares no
`tcp` codes can only be posted this way; the TCP dialects refuse it. The CAM
app chooses the pivot post automatically when a job on such a machine turns
the rotary.

## Contour wear compensation

The LinuxCNC post programs the nominal tool-centre path.
`G41 Dn` shifts it to the left when material is on the right of travel.
`G42 Dn` shifts it to the right when material is on the left. The post
selects the active tool number as `n` and uses its tool-table diameter
entry as a signed wear delta. Enter **twice the desired radial adjustment**
in that diameter entry. Enter `0.000 mm` for the nominal path or
`+0.100 mm` for a `+0.050 mm` radial shift away from the material. A
negative value shifts toward the material. The supported range is
`-0.200 mm` through `+0.200 mm` in the diameter entry. The tool's nominal
diameter is already included in the path, and its length register retains
the usual length offset. The program stops before compensation if the
entry is outside the allowed range.
[LinuxCNC G41/G42 and D register](https://linuxcnc.org/docs/stable/html/gcode/g-code.html#gcode:g41-g42),
[LinuxCNC signed diameter handling](https://github.com/LinuxCNC/linuxcnc/blob/2.9/src/emc/rs274ngc/interp_convert.cc#L1829-L1889).

Wear runs in G17 XY with the tool fixed along work Z and TCP off. The post
starts compensation on a G1 lead longer than `0.100 mm` in XY and cancels
it with G40 on a G1 exit longer than `0.200 mm` in XY. These checks use
the rounded program coordinates. Each arc radius must exceed `0.100 mm`
because one sign of wear makes that arc concave relative to the offset.
Compensation ends before any link, retract, reposition or tool change.
The post checks the side, register, cancellation and nominal geometry by
decoding the program with zero wear. Replay can apply a signed diameter
delta per register through `MachineConfig::wear_diameters_mm`.
[LinuxCNC G40 exit rule](https://linuxcnc.org/docs/stable/html/gcode/g-code.html#gcode:g40),
[LinuxCNC linear entry rule](https://github.com/LinuxCNC/linuxcnc/blob/2.9/src/emc/rs274ngc/interp_convert.cc#L4858-L4865).

## XYZ LinuxCNC gaps after legacy post removal

The camlib Motion post was retired on 2026-11-30. The canonical facing
snapshot in `tests/fixtures/tcp/xyz-facing.ngc` pins the replacement's
3-axis LinuxCNC output. The following legacy behavior remains absent or
differs in `linuxcnc-tcp`.

- **Floating-holder tapping.** The old post supported floating-holder G84.
  The LinuxCNC TCP dialect supports synchronized G33.1 on vertical cycles
  with TCP inactive. G84 in the generic ISO dialect has its own
  rigid-tapping contract.
- **Drill-cycle compaction.** Canonical G81 and G83 still compact when
  readback matches their legs. The old input could declare a drill or peck
  cycle alongside already expanded moves and compact that recorded run.
  TCP needs canonical cycle intent and the supported peck reentry.
- **Tool changes and clearance.** The standalone TCP dialect defaults to
  no G28. The STEP app supplies the job's G28 policy for rotary
  tables and the setup clearance from lowering. TCP assumes the lowered next move's start as
  the nominal M6 arrival and requires controller-managed tool changes.
- **Modal handoffs and coolant.** The TCP post emits flood M8, mist M7 and
  off M9. A LinuxCNC job with an explicit `air_via_m7` mapping uses M7 for air.
  The legacy post also applied a job coolant override, enforced the
  machine's flood and mist capabilities, mapped air to M7/M9 or to
  a configured M64/M65 pin, and verified digital-air files while preserving
  source line positions. It automatically cancelled an outgoing coolant
  mode, avoided duplicate coolant or spindle commands, emitted a bare S
  word for a same-direction speed change, and coalesced a stationary
  same-tool handoff across explicit shutdown and startup events. The
  replacement follows authored events.
- **Units, rates and limits.** The old post offered G20 inch output and
  rounded to whole RPM, whole mm/min or tenths of an inch/min. It
  rounded inward at machine feed and spindle limits, checked nominal
  XYZ spans against configured travel without a measured work offset,
  and exposed nominal spans and motion, block and segment counts. TCP
  emits metric output with its own precision and checks decoded physical
  travel with a measured carriage work offset and gauge length. TCP
  readback does not enforce the retired post's spindle and feed limits
  or run its general G-code verifier policy for cutting spindle state,
  tool assignments and feed-controlled clearance traverses.
- **Arcs and helices.** Chord lowering still handles geometry that misses
  a controller plane or the arc fit budget. The old machine envelope
  could also disable arcs or helices, restrict principal planes or cap
  sweep, and fall back to chords on a failed native arc block check. TCP
  XYZ uses all three principal planes and stops on final readback failure.
- **Path control and modal reset.** TCP starts in G61. Workbench
  LinuxCNC exports can blend consecutive checked XYZ cuts with G64 P/Q0,
  using P from the operation's tolerance budget. The
  old explicit G49, G92.1, M5 and M9 at startup and G49 at XYZ shutdown
  are absent from the TCP XYZ sequence.
- **Comments and source maps.** TCP still supports passive header, tool
  and operation comments and maps lowered items, moves and tool changes
  to physical NC lines. It has no N-word numbering, comment suppression
  option, mandatory setup identification with optional prose hidden,
  typed name and number comments, or automatic stock, touch-off and
  cutting-evidence header projection. The legacy map also indexed
  operation comment lines by operation ID and reported tool assignments
  and stationary rounded moves by original motion ordinal. TCP exposes
  canonical source locations and uses an absent line range for collapsed
  moves.
