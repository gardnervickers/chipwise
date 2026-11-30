# Mold BVH fixture

`mold.json.gz` contains a compact `TriMesh` tessellation of
`cam/samples/mold.step` from Chipwise commit
`42f033dc8d66a20cad52e905b4f5b971e20c216b`. The STEP SHA-256 is
`55aab00396bdb3ae5b85a54895688425cc493879638a29affc00f8324535b96c`.

The fixture was generated using the vendored `specify-core` at
`70f0496286b3a7c5c4cd435588a5490bd1b97a75` and Quiddity at
`dcba9d38c2b769d416b9d3cc086401b008dfe8fd`, with the patches pinned by
`cam/upstream-sources.json`. It uses the tessellation path in
`chipwise_cam::analyse_step` at a nominal **0.003 mm** chordal deflection,
the `ToleranceBudget::finishing()` tessellation share. The generator keeps
the kernel's usual angular deflection and the mesh export's four-decimal mm
coordinates. It preserves model coordinates, triangle winding, face ranges,
and the per-face vertex indexing. Analytic hints are `freeform` because the
mesh export carries only face IDs.

The kernel reported convergence for all 29 faces, with zero missing faces
and zero folded triangle drops. The exported coordinates leave 16 triangles
with zero area at four-decimal precision. The fixture keeps them as emitted.
It has 86,069 vertices and 169,544 triangles. The gzip file is 1,984,694 bytes
with SHA-256
`bd8c24d919c98580cae724fc947633c924d9af4731f47c09434ea7a999a8cdef`.

The exported face seams have gaps. Welding exactly equal coordinates and
dropping zero-area triangles leaves 1,968 boundary edges. In the measured
horizontal sections from Z = 28 mm through 34.9 mm, a section tolerance of 0 or
0.001 mm left open chains with seam gaps up to 0.004 mm. The measured sections
closed at 0.005 mm.

To regenerate, run `python3 cam/scripts/fetch_camlib.py` from the source
checkout to materialize or verify the pins. In a temporary Rust 2024 crate
outside the checkout, depend on the checkout's `cam/vendor/specify-core`
by absolute path and set `default-features = false`. Use this `src/main.rs`.

```rust
use specify_core::{mesh, part};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let source = std::env::args().nth(1).ok_or("STEP path required")?;
    let loaded = part::load_bytes("mold.step", std::fs::read(source)?)?;
    let mesh = mesh::mesh_with(&loaded, |face, _| {
        let result = mesh::face_mesh(&loaded, face, 0.003)?;
        eprintln!("face {face}: {} points, {} triangles, converged = {}, folded = {:?}",
            result.points.len(), result.triangles.len(), result.converged, result.folded_dropped);
        Ok(result)
    });
    assert!(mesh["missing"].as_array().unwrap().is_empty());
    println!("{mesh}");
    Ok(())
}
```

From the checkout, run it in the project's Nix development shell, with
`MOLD_TOOL` set to the temporary crate directory.

```sh
nix develop -c cargo run --offline --release --quiet --manifest-path "$MOLD_TOOL/Cargo.toml" \
  -- "$PWD/cam/samples/mold.step" > "$MOLD_TOOL/mesh.json"
```

Convert the export to the fixture with Python.

```python
import gzip
import json
import os
from pathlib import Path

mesh = json.loads((Path(os.environ["MOLD_TOOL"]) / "mesh.json").read_text())
vertices = [mesh["positions"][i:i+3] for i in range(0, len(mesh["positions"]), 3)]
triangles = [mesh["indices"][i:i+3] for i in range(0, len(mesh["indices"]), 3)]
face_of = [face for face, (_, count) in enumerate(mesh["faces"]) for _ in range(count)]
faces = [{"id": face, "hint": "freeform"} for face in range(len(mesh["faces"]))]
data = dict(vertices=vertices, triangles=triangles, face_of=face_of, faces=faces)
path = Path("crates/chipwise-geom/tests/fixtures/mesh/mold.json.gz")
with path.open("wb") as out, gzip.GzipFile(filename="", fileobj=out, mode="wb", mtime=0) as gz:
    gz.write(json.dumps(data, separators=(",", ":"), allow_nan=False).encode())
```
