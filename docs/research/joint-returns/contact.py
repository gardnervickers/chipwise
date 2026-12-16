"""Build a separate trace of the existing level replay for proposal generation."""

import json
import subprocess
import sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
from types import SimpleNamespace

here = Path(__file__).resolve().parent
src = here.parent / "continuous-eval"
sys.path.insert(0, str(src))
from evaluate import replay


def trace(job):
    t, k = job
    path = t / "branches" / f"{k}.exact.json"
    args = SimpleNamespace(
        replay=t / "contact",
        sample_step=0.06,
        coverage_step=0.04,
        angles=240,
        feed=600,
        link_feed=1200,
        lift_feed=18000,
        lift_seconds=0,
    )
    info, _ = replay(t / "levels" / f"{k}.txt", json.loads(path.read_text()), args)
    (t / "branches" / f"{k}.trace").write_text(info["flags"])
    print(k, flush=True)


if __name__ == "__main__":
    t = Path(sys.argv[1])
    code = (src / "replay.rs").read_text()
    for old, new in [
        (
            "let mut previous_end:",
            "let mut flags = String::new(); let mut previous_end:",
        ),
        (
            "for ends in path.windows(2) {",
            """flags.push('|'); for ends in path.windows(2) {flags.push('0');""",
        ),
        (
            "contacts[kind].record(",
            """if exposed>0 && flags.ends_with('0') {flags.pop();flags.push('1');} contacts[kind].record(""",
        ),
        (
            "let remaining = coverage.",
            'println!("flags {flags}"); let remaining = coverage.',
        ),
    ]:
        assert code.count(old) == 1, old
        code = code.replace(old, new)
    path = t / "contact.rs"
    path.write_text(code)
    subprocess.run(
        ["rustc", "--edition=2024", "-O", path, "-o", t / "contact"], check=True
    )
    with ProcessPoolExecutor(max_workers=3) as pool:
        list(pool.map(trace, [(t, k) for k in sys.argv[2:]]))
