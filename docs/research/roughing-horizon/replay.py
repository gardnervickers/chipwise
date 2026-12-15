"""Replay every distinct plan at two pitches. Check each against its inputs."""

import csv
import io
import json
import subprocess
import sys
from pathlib import Path


def main(filename, executable):
    plans = {}
    with Path(filename).open() as f:
        for row in csv.DictReader(f):
            if row["plan"]:
                plans.setdefault((row["case"], row["plan"]), []).append(row)
    expected = {}
    inputs = []
    for (name, plan), rows in plans.items():
        r = rows[0]
        methods = " ".join(row["method"] for row in rows)
        for pitch in ("0.125", "0.0625"):
            expected[name, methods, pitch] = rows
        inputs.append(
            json.dumps(
                {
                    "name": name,
                    "methods": methods,
                    "profile": list(map(int, r["profile"])),
                    "open": bool(int(r["open"])),
                    "length": int(r["length"]),
                    "rapid": int(r["rapid"]),
                    "strokes": [list(map(float, cut.split("/"))) for cut in plan.split()],
                }
            )
        )
    output = subprocess.run(
        [executable], input="\n".join(inputs) + "\n", text=True, check=True, stdout=subprocess.PIPE
    ).stdout
    for audit in csv.DictReader(io.StringIO(output)):
        rows = expected.pop((audit["case"], audit["methods"], audit["pitch_mm"]))
        for r in rows:
            assert all(
                int(audit[k]) == 0 for k in ("contacts", "excess", "missing", "unresolved_rings")
            ), audit
            assert int(audit["blocked"]) == float(r["blocked_mm3"]) * 64, audit
            assert abs(float(audit["clock_s"]) - float(r["seconds"])) <= 1e-6, audit
            assert float(audit["peak_mm2"]) <= float(r["cap_mm2"]), audit
            for measured, exact in zip(
                audit["per_stroke_mm2"].split(), r["contact_mm2"].split(), strict=True
            ):
                assert abs(float(measured) - float(exact)) < 0.05, (audit, r)
    assert not expected and plans
    sys.stdout.write(output)


if __name__ == "__main__":
    main(*sys.argv[1:])
