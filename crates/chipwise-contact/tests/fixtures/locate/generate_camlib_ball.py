#!/usr/bin/env python3
"""Generate the Z-up mold oracle with the vendored camlib implementation."""

import gzip
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile


HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[4]


def surface_mesh():
    path = ROOT / "crates/chipwise-geom/tests/fixtures/mesh/mold.json.gz"
    with gzip.open(path, "rt") as source:
        mold = json.load(source)
    vertices = list(map(tuple, mold["vertices"]))
    indices = []
    edges = set()
    collapsed = set()
    for triangle in mold["triangles"]:
        a, b, c = (vertices[index] for index in triangle)
        ab = [y - x for x, y in zip(a, b)]
        ac = [y - x for x, y in zip(a, c)]
        if all(ab[i - 2] * ac[i - 1] == ab[i - 1] * ac[i - 2] for i in range(3)):
            collapsed.add((min(a, b, c), max(a, b, c)))
        else:
            indices.append(triangle)
            edges.update(tuple(sorted(pair)) for pair in ((a, b), (b, c), (c, a)))
    # Camlib's public constructor rejects zero-area facets. The extremal
    # endpoints of each collapsed facet must be a retained edge, so removing
    # those facets leaves exactly the same set of points.
    if not collapsed <= edges:
        raise ValueError("A collapsed mold facet is missing from the retained surface.")
    print(f"Preserved {len(mold['triangles']) - len(indices)} collapsed facets as edges.")
    return dict(
        version=1, units="mm", surface_error_mm=0.003, source=None,
        vertices=vertices, indices=indices,
    )


def main():
    camlib = ROOT / "cam/vendor/camlib"
    pin = json.loads((ROOT / "cam/upstream-sources.json").read_text())["camlib"]
    stamp = json.loads((camlib / ".chipwise-source.json").read_text())
    if stamp["commit"] != pin["commit"] or stamp["patches"] != pin["patches"]:
        raise ValueError("Materialize the pinned camlib with cam/scripts/fetch_camlib.py first.")
    with tempfile.TemporaryDirectory(prefix="chipwise-locate-reference-") as directory:
        project = Path(directory)
        (project / "src").mkdir()
        shutil.copyfile(HERE / "camlib_ball_reference.rs", project / "src/main.rs")
        shutil.copyfile(camlib / "Cargo.lock", project / "Cargo.lock")
        (project / "Cargo.toml").write_text(
            '[package]\nname = "chipwise-locate-reference"\nversion = "0.0.0"\n'
            'edition = "2024"\n\n[dependencies]\n'
            f"camlib = {{ path = {json.dumps(str(camlib))} }}\n"
            'serde_json = { version = "1", features = ["float_roundtrip"] }\n'
        )
        result = subprocess.run(
            ["cargo", "run", "--release", "--quiet", "--manifest-path", project / "Cargo.toml"],
            input=json.dumps(surface_mesh(), separators=(",", ":")),
            text=True,
            stdout=subprocess.PIPE,
            env={**os.environ, "CARGO_TARGET_DIR": str(ROOT / "target/locate-reference")},
            check=True,
        )
    data = json.loads(result.stdout)
    payload = json.dumps(data, separators=(",", ":"), allow_nan=False).encode()
    with (HERE / "camlib-ball-mold.json.gz").open("wb") as output:
        with gzip.GzipFile(filename="", fileobj=output, mode="wb", mtime=0) as compressed:
            compressed.write(payload)
    print(f"{sum(z is None for z in data['tip_z'])} misses in {len(data['tip_z'])} queries.")


if __name__ == "__main__":
    main()
