# Posted G-code verification

The Rust types in [src/contract.rs](src/contract.rs) define the JSON contract. XYZ values are arrays in X, Y, Z order. Distances and positions are in mm, rates in mm/min, spindle speed in RPM, and times in seconds. Lines are 1-based physical file lines, independent of G-code `N` words. Indices into motion and segment arrays are 0-based. Omitted optional fields in the report have no value.

## Machine input

`chipwise.machine-config/1` describes the machine and its state at the start of the posted file. Each field can be omitted. Omitted work offset translations and home positions are zero. Work offsets use the keys `G54` through `G59` and `G59.1` through `G59.3`. Tool keys are decimal tool numbers. A tool entry supplies a signed Z length and a nonnegative diameter. Diameter is available for machine data interchange.

`g28` and `g30` set the two home positions in machine coordinates. `initial_machine_xyz` defaults to `[0,0,0]`. Set `initial_tool` for a controller that starts with a known tool loaded. The optional `tool_change_xyz_by_line` object maps one-based M6 source lines to assumed final machine positions. These points initialize subsequent motion. The controller's travel during M6 requires separate validation. `rapid_rate_mm_min` defaults to 3000 and is used for timing. `block_delete` defaults to false, which executes slash-prefixed blocks. An empty tool table permits tool numbers and assumes zero length for `G43`. A populated table is authoritative for tool selection and configured lengths. Bare `G43` and `G43 H0` use the loaded tool under the standard non-random changer model.

Nominal CAM readback can supply `tool_change_retract_lines`, a list of one-based source lines containing `G91 G28 Z0` before a controller-managed M6. The interpreter checks those blocks and uses the declared M6 endpoint for the subsequent planned motion. Leave this list empty to include G28 travel using the controller's configured `g28` position.

Supply `rotary_a`, `rotary_b`, or `rotary_c` to enable the named rotary axis. Each optional `initial_deg` defaults to zero, `rapid_rate_deg_min` defaults to 360, and `work_offsets` maps the same WCS keys to angular offsets in degrees. Omitted angular offsets are zero. Supply `g28` or `g30` for axes moved by the corresponding return. M6 leaves the rotary positions unchanged. A profile can declare `wrapped:true`. Absolute addresses on that axis require a controller-specific direction model and stop replay at the offending block. Incremental and explicit machine coordinates retain their direct meaning.

A `tcp` object enables configured modal G words. Each entry is expressed in tenths, with `on:[434,435]` and `off:[490]` by default. The optional `tcp_m` pair contains distinct controller remaps in engage/disengage order, each in M100–M999. Put each remap on its own line. An M switch changes the interpolation frame and preserves the active tool length. The interpreter reports those switches as `tcp_mode_change` events. The decoder supports a single fixed work offset while TCP is active. Select it before enabling TCP and cancel TCP before G28, G30, G53, rigid tapping, or a tool change. Canned cycles in TCP require `tcp_cycles: true` and fixed rotary coordinates.

While G43.5 is active, I/J/K on G0 or G1 specify a part-frame tool axis. Missing components are zero. The interpreter normalizes the vector and asks the inverse kinematics adapter to select continuous unwrapped ABC. A zero vector or a block combining the vector with explicit ABC produces an error. The resolved angles are modal for subsequent motion. G43.5 blocks without a vector retain normal angular-word behavior. I/J/K on G2 or G3 specify the arc center.

<!-- example: machine -->

```json
{
  "schema": "chipwise.machine-config/1",
  "work_offsets": {"G54": [10, 20, 30], "G55": [60, 20, 30]},
  "tools": {"1": {"length_mm": 50, "diameter_mm": 6}},
  "g28": [0, 0, 110],
  "g30": [50, 0, 110],
  "initial_machine_xyz": [0, 0, 100],
  "rapid_rate_mm_min": 3000,
  "block_delete": false
}
```

## Limits input

`chipwise.machine-limits/1` configures independent checks. All limits are optional. Travel and `safe_z_mm` are in machine coordinates. `travel_min` and `travel_max` independently bound all three axes. An empty `allowed_tools` array disallows every tool, while omission leaves the list unconstrained. `require_coolant_while_cutting` defaults to false and accepts either mist or flood when enabled.

The `a_min_deg` and `a_max_deg` fields bound the unwrapped machine A coordinate. The equivalent B and C fields follow the same convention. A violation produces the corresponding axis code such as `c_travel_exceeded`. Machine XYZ limits and safe-Z verification in TCP mode require inverse kinematics.

<!-- example: limits -->

```json
{
  "schema": "chipwise.machine-limits/1",
  "travel_min": [-100, -100, 0],
  "travel_max": [250, 150, 125],
  "rpm_min": 500,
  "rpm_max": 12000,
  "max_feed_mm_min": 3000,
  "max_plunge_feed_mm_min": 250,
  "allowed_tools": [1, 2],
  "require_coolant_while_cutting": true,
  "safe_z_mm": 85
}
```

## Planned input

`chipwise.planned-motions/1` contains expected motions in the active work coordinate frame. `schema` and `motions` are required. `start_work` is the expected initial work XYZ at the first motion. Omission anchors the first motion at the observed work start. `work_offset` defaults to `G54`, and individual motions may override it.

Each motion requires `kind` (`rapid`, `feed`, or `arc`) and its `end` XYZ. Arcs also require `center`, `plane` (`xy`, `zx`, or `yz`), and `direction` (`cw` or `ccw`). `turns` is a positive integer and defaults to 1. For an arc with distinct in-plane endpoints, it counts the directed partial sweep plus any additional full revolutions. Coincident in-plane endpoints represent full revolutions. The center's in-plane components define the arc. The perpendicular coordinate of the path interpolates from start to end.

`feed_mm_min`, `rpm`, and `tool` constrain metadata when supplied. Comparison uses an effective RPM of zero for a stopped spindle. `op_id` lets the report summarize comparison by CAM operation. `tool_changes` is an optional ordered list of `{before_motion, tool, position_after_work?}` entries. Supply the full list to compare tool changes and their motion boundaries. `position_after_work` gives the work-coordinate start for the next motion after a controller-managed tool change. Set the corresponding machine-coordinate point in the machine config. Index `motions.length` refers to the boundary after the last motion. Include planned rapids such as approach and retract with their work-coordinate endpoints. Omit zero-distance linear moves. Expand planned canned cycles into comparable rapid and feed strokes.

`start_a` gives initial work A in degrees and `start_bc` gives initial work B and C in that order. Omitted angles default to zero. Supply `end_a` or `end_bc` on a motion that changes those angles. Subsequent motions inherit the last values. For TCP motions set `interpolation:"tcp"`. A motion after a TCP switch needs an explicit `start` XYZ in the new frame. G94 pure rotary motions can specify `feed_deg_min`. G93 motions can specify `inverse_time` to compare the commanded reciprocal-minutes F word directly. G95 motions can specify `feed_per_rev` to compare programmed feed per spindle revolution.

<!-- example: planned -->

```json
{
  "schema": "chipwise.planned-motions/1",
  "start_work": [-10, -20, 20],
  "work_offset": "G54",
  "tool_changes": [{"before_motion": 0, "tool": 1}],
  "motions": [
    {"kind": "rapid", "end": [0, 0, 5], "tool": 1, "op_id": "pocket"},
    {"kind": "feed", "end": [0, 0, -1], "feed_mm_min": 200, "rpm": 6000, "tool": 1, "op_id": "pocket"},
    {
      "kind": "arc",
      "end": [5, 5, -1],
      "center": [0, 5, -1],
      "plane": "xy",
      "direction": "ccw",
      "turns": 1,
      "feed_mm_min": 700,
      "rpm": 6000,
      "tool": 1,
      "op_id": "pocket"
    }
  ]
}
```

## Tolerances input

`chipwise.gcode-tolerances/1` configures plan comparison. Defaults are shown below. `position_mm` bounds endpoint and direct geometry deviation. `chord_mm` bounds a linearized arc against its curved path. `feed_percent` and `rpm_percent` are percentage points relative to the planned values. A planned rate of zero matches zero. `safe_z_mm` optionally sets the rapid floor in machine Z. With `verify`, comparison uses the higher of the two safe-Z values from limits and tolerances.

`rotary_deg` bounds deviation on each rotary axis independently of Cartesian geometry and defaults to 0.01°.

<!-- example: tolerances -->

```json
{
  "schema": "chipwise.gcode-tolerances/1",
  "position_mm": 0.01,
  "chord_mm": 0.05,
  "feed_percent": 1.0,
  "rpm_percent": 1.0,
  "safe_z_mm": null
}
```

Limits, machine configuration, and tolerances accept omitted schema fields for convenience. Supply schema IDs when exchanging data between applications. An explicit schema ID must match the supported version.

## Report

Each command emits `chipwise.gcode-report/1` under `--json`. `program` always contains the decoded `segments`, `events`, `diagnostics`, `totals`, and `program_ended`. `findings` is present for `check` and `verify` and includes interpreter diagnostics. `comparison` is present for `compare` and for `verify` with a plan.

<!-- example: report -->

```json
{
  "schema": "chipwise.gcode-report/1",
  "program": {
    "segments": [
      {
        "kind": "rapid",
        "start_work": [0, 0, 0],
        "end_work": [0, 0, 10],
        "start_machine": [0, 0, 0],
        "end_machine": [0, 0, 10],
        "spindle_rpm": 0,
        "spindle_direction": "off",
        "work_offset": "G54",
        "coolant": {"mist": false, "flood": false},
        "line": 1
      }
    ],
    "events": [{"kind": "program_end", "line": 2, "before_segment": 1, "code": "M30"}],
    "diagnostics": [],
    "totals": {"by_tool": [{"rapid_mm": 10, "feed_mm": 0}], "estimated_seconds": 0.2},
    "program_ended": true
  },
  "findings": [],
  "comparison": {
    "matches": true,
    "max_deviation_mm": 0,
    "unmatched_planned": 0,
    "unmatched_interpreted": 0,
    "operations": {"approach": "matched"}
  }
}
```

### Segments and totals

| Field | Meaning |
| --- | --- |
| `kind` | `rapid`, `feed`, `arc_cw`, `arc_ccw`, `dwell`, or `cycle-derived`. |
| `start_work`, `end_work`, `start_machine`, `end_machine` | Travel endpoints in each coordinate frame, evaluated under the offsets active for the segment. In joint mode, machine position equals work position plus the work translation and active Z tool-length offset. TCP work XYZ is the tip in the emitted program frame. Its machine XYZ fields only record the nominal work translation. Use the simulator’s inverse kinematics for resolved carriage position. |
| `arc` | On an arc, `{center_work, center_machine, plane, turns, sweep_radians}`. The sweep is signed and is positive counterclockwise in the ordered plane axes. The out-of-plane center coordinate is the arc's starting coordinate on that axis. |
| `start_a`, `end_a`, `start_machine_a`, `end_machine_a` | Unwrapped endpoints of A in work and machine degrees. Omitted angles are zero. |
| `start_bc`, `end_bc`, `start_machine_bc`, `end_machine_bc` | The corresponding B/C endpoints as arrays in axis order. |
| `interpolation` | `tcp` when XYZ and arc geometry are in the part frame and rotations are coordinated in ABC. Omission means joint interpolation. |
| `tool_axis` | Normalized part-frame tool axis supplied by G43.5 I/J/K. ABC endpoints carry the resolved orientation. |
| `semantic` | An optional CAM role from a source annotation. |
| `feed_mm_min`, `feed_deg_min`, `inverse_time`, `feed_per_rev` | Cartesian feed, pure rotary feed, the G93 F word, and the G95 feed in mm/rev or deg/rev. G93 and G95 retain the corresponding effective feed when it can be determined. |
| `spindle_rpm`, `spindle_direction` | Programmed S setpoint and `off`, `cw`, or `ccw` state. A stopped spindle can retain a setpoint. |
| `tool`, `tool_length_offset` | Loaded tool when present and active `{h, length_mm}` when present. |
| `work_offset`, `coolant` | Active work offset code and `{mist, flood}` booleans. |
| `line` | Posted source line for the motion. |
| `cycle`, `cycle_motion` | Owning code such as `G83` and effective `rapid`, `feed`, or `dwell` on a cycle-derived segment. |
| `dwell_seconds` | Dwell duration when applicable. |

`totals.by_tool` entries contain optional `tool`, `rapid_mm`, and `feed_mm`. A missing tool groups motion and dwell with no loaded tool. Each configured axis has a `totals.rotary_a`, `totals.rotary_b`, or `totals.rotary_c` entry with its `start_machine_deg`, `end_machine_deg`, signed `net_turns`, and accumulated `travel_deg`. `totals.estimated_seconds` sums distance over feed or configured rapid rate, G93 times of 60/F seconds, and explicit dwell duration. For G95, the effective feed multiplies the programmed rate by the current running spindle speed. If that speed is unavailable, the estimate uses coordinated rapid timing and emits `feed_per_rev_missing_spindle`. Timing assumes constant programmed speed and models independent segment lengths. Acceleration, blending, spindle ramp and operator waits are outside this estimate.

### Events

Each event has `kind`, `line`, and `before_segment`. The index points to the next segment and may equal `segments.length`. Events at the same boundary are ordered. `code` is the triggering word when available.

| Kind | Optional payload |
| --- | --- |
| `tool_change` | `tool` |
| `spindle_change` | `spindle_rpm`, `spindle_direction` |
| `coolant_change` | `coolant` |
| `work_offset_change` | `work_offset` |
| `tool_length_offset_change` | `tool_length_offset` when engaged |
| `program_stop`, `program_end` | Triggering M code in `code` |
| `path_control` | `path_tolerance_mm`, `naive_cam_tolerance_mm` when specified |
| `message` | `message` plain text |

`program_ended` records execution of M2 or M30. Paired percent delimiters can close the file. The checker requires an explicit end for the posted-program workflow.

### Findings and comparison

Each finding has `severity` (`error` or `warning`), a stable snake-case `code`, and plain-text `message`. It may also carry `line` and a machine-coordinate `xyz`. Prefer `line` when linking back to the posted file. Codes include `travel_exceeded`, `rpm_out_of_range`, `feed_exceeds_max`, `cut_with_spindle_off`, `cut_without_tool`, `cut_before_tool_length_offset`, `feed_zero`, `rapid_below_safe_z_into_cut`, `arc_radius_mismatch`, `unknown_tool`, `no_program_end`, and `unsupported_code`. Cutting with a missing or stale tool length offset produces a warning. Interpret and machine limit failures produce errors. Treat unrecognized codes according to their severity and display the message verbatim.

`comparison.matches` is the overall comparison status. On divergence, `first_divergence` carries `code` and `message`, plus the posted `line`, zero-based `planned_motion` index, and work-coordinate `xyz` when available. The report includes `max_deviation_mm` over the compared prefix, using conservative bounds for curved paths. It also includes counts of `unmatched_planned` and `unmatched_interpreted` motions, and an `operations` map from `op_id` to `matched`, `diverged`, or `unmatched` after that walk.

Comparison works in sequence and aligns collinear feed splits and merges and chord-controlled arc linearization. Rapid endpoints must match. With a configured safe Z, rapid traversal must also satisfy the machine-coordinate floor. Dwell is included in interpretation and timing and has no planned motion kind.

## LinuxCNC execution model

The initial model is a stopped three-axis mill with no active tool or length offset, metric units, absolute linear positioning, relative arc centers, XY plane, feed per minute, G54, G99, and canceled motion. Supply a posted header to establish the intended modes. Recognized words on a block are applied in controller execution order. A G94 feed word uses the unit mode active before a same-block G20 or G21. Set the unit mode before the feed block when changing units. G93 requires F on every interpolated move. Decoding errors stop the verifier at the offending block and leave the interpreted prefix available for inspection.

The verifier models XYZ line and arc interpolation, programmed feed and spindle, coordinate and tool-length translation, home moves, and canned cycles G73, G81, G82, G83, G84, G85, and G89. G84 models a floating tap with spindle reversal. G73 and G83 use the standard LinuxCNC peck backoff. Arc center-format validation uses the LinuxCNC 2.9 defaults for the active unit mode. Arc travel is evaluated at interior extrema as well as endpoints. The checker treats feed and arc moves as cutting by default. The plunge limit applies to straight downward Z feeds. Safe Z applies to lateral rapids and downward Z rapids outside a canned cycle. Vertical retracts and internal vertical cycle moves can cross the clearance floor. [LinuxCNC 2.9 canned-cycle implementation](https://github.com/LinuxCNC/linuxcnc/blob/2.9/src/emc/rs274ngc/interp_cycles.cc), [LinuxCNC 2.9 arc tolerances](https://github.com/LinuxCNC/linuxcnc/blob/2.9/src/emc/rs274ngc/interp_internal.hh).

Source annotations use exact move labels `Rapid`, `Lead`, `Plunge`, `Ramp`, `Cut`, `Link`, and `Retract`. Prefix forms include `(MOVE: Cut)`, `(MOVE Cut)`, `(CAM MOVE Ramp)`, and `; semantic=retract`. A standalone annotation applies to the next noncomment block. Only directly emitted motion receives a role. Annotated moves keep the existing MSG and DEBUG rules. Explicit Rapid, Link, and Retract feed moves are exempt from spindle and coolant cutting-state checks. Programmed feed and machine envelope checks still apply. The fixed safe-Z floor applies to commanded rapid motion.

Local O-word subroutines may be declared before calling them with no arguments. Calls emit motions with the source lines of the subroutine body. The last active comment on a line can emit a MSG or DEBUG event. DEBUG content is preserved as text.

Vertical rigid tapping uses G33.1 with Z and positive K pitch. The verifier models the commanded plunge and synchronized return as two feed segments at pitch times spindle RPM, reversing the spindle on return. Reversal overtravel requires controller and setup data. [LinuxCNC 2.9 G33.1](https://linuxcnc.org/docs/2.9/html/gcode/g-code.html#gcode:g33.1).

G84 models a right-hand floating-holder cycle at the programmed feed. The post computes F from posted spindle RPM times pitch, supplies zero dwell and cancels each cycle with G80. The cycle returns to the selected clearance plane at feed, then the controller restores clockwise spindle rotation. [LinuxCNC 2.9 G84](https://linuxcnc.org/docs/2.9/html/gcode/g-code.html#gcode:g84), [LinuxCNC canned-cycle implementation](https://github.com/LinuxCNC/linuxcnc/blob/2.9/src/emc/rs274ngc/interp_cycles.cc).

Configured rotary axes follow G90 or G91 in degrees through G0/G1 and interpolate linearly with arc fraction during G2/G3. G94 uses degrees per minute along the ABC coordinate vector for pure rotary motion and Cartesian units per minute when XYZ also moves. G20 and G21 leave rotary positions and pure rotary feeds in degrees. [LinuxCNC coordinated motion and feed rates](https://linuxcnc.org/docs/2.9/html/gcode/machining-center.html#sub:feed-rate).

G97 selects fixed RPM and G92.1 clears stored offsets. The interpreter recognizes M64 and M65 with integer output pins. Digital output wiring is controller-specific. The model reports unsupported features such as active cutter-radius compensation, parameters and expressions, probing, auxiliary axes beyond XYZABC, and controller-specific remaps. M6 travel depends on the controller INI configuration. A declared pose resets position after M6 without modeling the route. Path control mode is recorded. Stock, fixtures, servo dynamics and actual controller coordinates require a separate model or machine validation. Use the setup data for the posted file. [LinuxCNC G-code reference](https://linuxcnc.org/docs/stable/html/gcode/g-code.html), [LinuxCNC language overview and execution order](https://linuxcnc.org/docs/stable/html/gcode/overview.html).

## In-process API

Use `verify(&str, &MachineConfig, &Limits, Option<&PlannedProgram>, &Tolerances) -> Report` from `chipwise_gcode` at the post endpoint. Pass the posted UTF-8 source and the machine snapshot and limits that apply to the setup. Build the planned JSON from the CAM motion stream before posting and deserialize it into `PlannedProgram`, or construct the same Rust type directly. Serialize `Report` for the response. The Post checks list can use `findings` and `comparison.first_divergence`, including line numbers for jumps to source.

For separate stages, use `linuxcnc::interpret(&str, &MachineConfig) -> InterpretedProgram`, `check::check(&InterpretedProgram, &Limits) -> Vec<Finding>`, and `compare::compare(&InterpretedProgram, &PlannedProgram, &Tolerances) -> Comparison`.

Use `linuxcnc::interpret_with_tcp_frames` to replay TCP. Supply a callback that takes the current work XYZ, ABC, transition direction, and active tool. It returns the same physical pose in the new command frame. Modal or incremental moves and arc geometry are then evaluated from that pose. Plain `interpret` reports a missing kinematic model at TCP activation. For G43.5 orientation vectors use `linuxcnc::interpret_with_tcp_kinematics` and supply the orientation solver as well. It receives the tip and axis in the emitted program frame, the previous work ABC, the rotary work-to-machine offsets, the XYZ carriage offsets including active tool length, and the active tool. Return work ABC from the selected inverse branch.

The CLI uses exit 0 on a report without errors or comparison divergence, exit 1 on either verification failure, and exit 2 for invalid arguments, unreadable files, invalid input JSON, or output errors.
