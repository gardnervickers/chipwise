# Posted G-code fixtures

The `chipwise-gcode` golden test discovers cases under `<post-id>/<case>/` and reads the following files.

- `program.ngc` with the posted G-code.
- `limits.json` with the machine limits used by the checks.
- `machine.json` with the interpreter's work and tool offsets, home positions, and rapid rate. This file is optional and omitted values use the interpreter defaults.
- `planned.json` with the planned work-coordinate motions when the case also tests comparison. This file is optional.
- `expected.json` with the complete verification report.

Use the [JSON contract](../../crates/chipwise-gcode/CONTRACT.md) for report and input fields. Add a case to an existing post directory or create a directory for a new post ID. The test uses the LinuxCNC interpreter for the programs in these fixture directories.

After adding or changing a case, regenerate the reports and inspect the diff.

```sh
UPDATE_GOLDEN=1 cargo test -p chipwise-gcode
cargo test -p chipwise-gcode
```

If Cargo is only available in the project shell, run `nix develop -c env UPDATE_GOLDEN=1 cargo test -p chipwise-gcode` and `nix develop -c cargo test -p chipwise-gcode`.

Read the changed segment coordinates and findings before committing a report. A failing case should show the intended finding on the posted source line. In `linuxcnc/arc-travel`, both endpoints are within travel and the arc's interior exceeds X max. The two `peck-g98` and `peck-g99` cases differ only in retract mode. The comparison cases include a quarter-circle posted as chord moves and a slot that reaches the planned endpoint after a lateral deviation.
