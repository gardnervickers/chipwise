"""Freeze generated traces deterministically, including failed operations."""

import gzip
import hashlib
import json
import sys
from pathlib import Path

here = Path(__file__).resolve().parent


def freeze(source):
    dest = here / "fusion"
    dest.mkdir(exist_ok=True)
    for name in [
        *json.loads((here / "cases.json").read_text()),
        *(
            p.stem
            for p in sorted(
                [*source.glob("multi-*.json"), *source.glob("retry-*.json")]
            )
        ),
    ]:
        meta = json.loads((source / f"{name}.json").read_text())
        assert meta["case"] == name
        if meta.get("exported"):
            raw = (source / f"{name}.csv").read_bytes()
            assert raw.startswith(b"type,movement,x,y,z,feed") and raw.strip().endswith(
                b"end,0,0,0,0,0"
            )
            meta["trace_sha256"] = hashlib.sha256(raw).hexdigest()
            (dest / f"{name}.csv.gz").write_bytes(
                gzip.compress(raw, compresslevel=6, mtime=0)
            )
        elif not (meta["warning"] or meta["error"]):
            raise ValueError(f"Unfinished: {name}")
        if name.startswith(("multi-", "retry-")):
            step = source / (name[6:] + ".step")
            meta["step_sha256"] = hashlib.sha256(step.read_bytes()).hexdigest()
        (dest / f"{name}.json").write_text(json.dumps(meta, indent=2) + "\n")


if __name__ == "__main__":
    freeze(Path(sys.argv[1]))
