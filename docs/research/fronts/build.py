"""Instrument the existing research replay without changing stock behavior."""

import subprocess
import sys
from pathlib import Path

here = Path(__file__).resolve().parent
src = (here.parent / "continuous-eval/replay.rs").read_text()
out = Path(sys.argv[1])
for old, new in [
    (
        "let mut previous_end:",
        "let mut runs = runs::Runs::default(); let mut previous_end:",
    ),
    ("previous_chord = None;", "runs.stop(); previous_chord = None;"),
    (
        "last_engaged = kind == 0 && exposed > 0;",
        """last_engaged = kind == 0 && exposed > 0;
    if kind < 2 {
        let alignment = if i == 0 && len >= 0.001 {
            previous_chord.map_or(1., |(_, v, _)| dot(v, chord.unit))
        } else { 1. };
        runs.sample(last_engaged, step, radius, alignment);
    }""",
    ),
    ("let remaining = coverage.", "runs.report(radius); let remaining = coverage."),
]:
    assert old in src, old
    src = src.replace(old, new)
src += '\n#[path="' + str(here / "runs.rs") + '"] mod runs;\n'
path = out / "instrumented.rs"
path.write_text(src)
subprocess.run(["rustc", "--edition=2024", "-O", path, "-o", out / "runs"], check=True)
