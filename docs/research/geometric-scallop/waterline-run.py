"""Run one geometric scallop qualification case in the NixOS project shell."""
import argparse
import json
import os
from pathlib import Path
import platform
import resource
import shutil
import subprocess
import time

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("label")
parser.add_argument("mode", choices=("target", "manual"))
parser.add_argument("case")
parser.add_argument("mesh")
parser.add_argument("allowance")
args = parser.parse_args()
archive = Path.home() / ".local/state/chipwise/waterline-627" / args.label
archive.mkdir(parents=True, exist_ok=False)
for path in ("crates/chipwise/examples/geometric_scallop_probe.rs",
             "crates/chipwise/examples/geometric_scallop_probe/chord.rs", __file__):
    shutil.copyfile(path, archive / Path(path).name)
with (archive / "source.txt").open("w") as stream:
    for cmd in (["git", "show", "-s", "--format=%H %T", "HEAD"],
                ["git", "status", "--short"], ["rustc", "--version"], ["lscpu"]):
        subprocess.run(cmd, stdout=stream, check=True)
with (archive / "source.patch").open("wb") as stream:
    subprocess.run(["git", "diff", "--binary", "HEAD"],
                   stdout=stream, check=True)
env = dict(os.environ, CHIPWISE_PROBE_MESH_LIMIT=args.mesh,
           CHIPWISE_PROBE_ALLOWANCE=args.allowance, CHIPWISE_PROBE_TARGET="0.005",
           RAYON_NUM_THREADS="2", CARGO_INCREMENTAL="0", CHIPWISE_CAM_TIMINGS="1")
subprocess.run(["cargo", "build", "--locked", "--profile", "quick", "-p",
                "chipwise", "--example", "geometric_scallop_probe"],
               env=env, check=True)
executable = Path(env["CARGO_TARGET_DIR"]) / "quick/examples/geometric_scallop_probe"
env["CHIPWISE_PROBE_ARCHIVE"] = str(archive)
started = time.monotonic()
with (archive / "outcome.jsonl").open("wb") as stream:
    process = subprocess.Popen(["timeout", "--kill-after=10s", "720s", str(executable),
                                args.mode, args.case], stdout=stream, env=env)
    # wait4 reports resource use of the timed process tree and excludes Cargo.
    _, status, usage = os.wait4(process.pid, 0)
    process.returncode = os.waitstatus_to_exitcode(status)
print(json.dumps({"label": args.label, "host": platform.node(), "args": vars(args),
                  "rayon_threads": env["RAYON_NUM_THREADS"],
                  "elapsed_s": time.monotonic() - started,
                  "max_rss_kib": usage.ru_maxrss, "cpu_user_s": usage.ru_utime,
                  "cpu_system_s": usage.ru_stime, "archive": str(archive)}),
      flush=True)
raise SystemExit(process.returncode)
