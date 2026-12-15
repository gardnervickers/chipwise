"""Run each replay in a fresh process. Write CSV to stdout."""

import csv
import hashlib
import json
import os
import subprocess
import sys

PITCH = 1 / 128
MODES = ["coarse", "fine", "aligned", "raw", "selected"]


def run(case, mode, x, y, pitch, pieces):
    child = subprocess.Popen(
        [sys.argv[1], case, mode, str(x), str(y), str(pitch), str(pieces)],
        env=dict(os.environ, RAYON_NUM_THREADS="2"),
        stdout=subprocess.PIPE,
    )
    data = child.stdout.read()
    _, status, usage = os.wait4(child.pid, 0)
    child.returncode = os.waitstatus_to_exitcode(status)
    if child.returncode:
        raise SystemExit(f"{child.args} exited {child.returncode}")
    row = json.loads(data)
    row["rss_bytes"] = usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024)
    mask = bytes.fromhex(row.pop("mask"))
    row["sha256"] = hashlib.sha256(mask).hexdigest()
    return row, int.from_bytes(mask, "big")


def matrix():
    for case in ["straight", "offset", "diagonal", "wide", "nick"]:
        yield case, 0, 0, PITCH, 32, (4 if case == "nick" else 1)
    yield "nick", PITCH / 2, 0, PITCH, 32, 1
    yield "nick", 0.013, -0.002, PITCH, 32, 1
    # Place samples exactly at x or y = 0, a possible grid tie.
    for pitch in (PITCH, 0.009, 0.010, 0.012, 0.013, 0.020):
        yield "nick", 1 / 1024, 1 / 1024, pitch, 32, 1
    yield "nick", 0, 0, PITCH, 512, 4
    yield "nick", 0, 0, PITCH, 8192, 4


def main():
    writer = None
    reference = None
    for case, x, y, pitch, pieces, count in matrix():
        for i in range(count):
            # Long histories subdivide only shallow passes remote from
            # the test plane. Compare to the original complete fine run.
            modes = MODES if pieces == 32 else ["aligned", "selected"]
            results = [
                run(case, mode, x, y, pitch, pieces)
                for mode in (modes if i % 2 == 0 else modes[::-1])
            ]
            masks = {row["mode"]: mask for row, mask in results}
            assert masks["aligned"] == masks["selected"]
            if pieces == 32:
                whole = next(mask for row, mask in results if row["mode"] == "fine")
                if (case, x, y) == ("nick", 0, 0):
                    assert reference is None or reference == whole
                    reference = whole
            else:
                whole = reference
            for row, mask in results:
                row["round"] = i + 1
                row["vs_fine"] = (mask ^ whole).bit_count()
                if row["mode"] in ("aligned", "selected") and pitch == PITCH:
                    assert row["vs_fine"] == 0
                if writer is None:
                    writer = csv.DictWriter(sys.stdout, row.keys(), lineterminator="\n")
                    writer.writeheader()
                writer.writerow(row)


if __name__ == "__main__":
    main()
