"""Run the saddle refinement study on Linux. Emit one JSON record per process."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def cases():
    for case in ("scallop", "x6", "y6", "x", "y"):
        for cap in ([], ["0.005"], ["0.002"]):
            yield [case, *cap]
    for option in ("--grip 1", "--grip 2", "--index-a 0", "--index-a 5"):
        yield ["y6", "0.005", *option.split()]
    for machine in ("generic-tcp-trunnion", "xyzbc-head-head"):
        for motion in ([], ["--swing"]):
            yield ["y6", "0.005", "--machine", machine, *motion]


def probe(binary, args):
    # A temporary file avoids pipes filling while wait4 collects peak RSS.
    with tempfile.TemporaryFile() as out, tempfile.TemporaryFile() as err:
        proc = subprocess.Popen([binary, "--probe", *args], stdout=out, stderr=err)
        _, status, usage = os.wait4(proc.pid, 0)
        proc.returncode = os.waitstatus_to_exitcode(status)
        record = {"args": args, "rss_kib": usage.ru_maxrss, "status": proc.returncode}
        if proc.returncode:
            err.seek(0)
            record["error"] = err.read().decode()
        else:
            out.seek(0)
            record["measurement"] = json.load(out)
        return record


if __name__ == "__main__":
    if sys.platform != "linux":
        raise SystemExit("Run on Linux for peak RSS in KiB")
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--format-version=1", "--no-deps"]))
    example = Path(metadata["target_directory"]) / "quick/examples/saddle"
    for arguments in cases():
        print(json.dumps(probe(example, arguments)), flush=True)
