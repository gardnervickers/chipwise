# Camlib differential fixtures

The inputs come from camlib at `d05c0df8d74d6b766e1460da4c70010005e676f8`
under the MIT license, copyright 2026 camlib contributors. See
[the license notice](../../../src/plane2d/LICENSE.camlib.md).

| Camlib source | Cases |
| --- | --- |
| `tests/planar.rs` and `src/fixtures.rs` | Rectangle, circle, annulus, narrow channel, island, translated and rotated offsets, merged holes and components, Boolean identities, the generated short step, and simple and chorded curved Booleans |
| `src/planar/difference/tests.rs` and `fixtures/planar/residual-offset-layers.json` | Nested annuli, disjoint and crossing holes, ambiguous matching, and four saved residual layers |

The 50 cases store the upstream backend, output area, perimeter, loop counts,
arc count and approximation report. The signed clearance probes include interior
and exterior locations, plus a vertex and segment midpoint on each half of
each output loop. A null clearance represents an empty result. Construction
error excludes any source uncertainty already present in the saved residual
layers because both kernels operate on the same input coordinates.

## Regenerate expectations

The fixture was generated in a temporary Cargo package using the pinned,
materialized camlib and its public `prepare`, `offset_prepared`,
`boolean_prepared`, `summary` and `query` methods. Chipwise's positive
offset expands the region. The generator negates the requested offset before
calling camlib. Chipwise tests read only the saved JSON.

From the Chipwise repo root, run `python3 cam/scripts/fetch_camlib.py` first.
Use these commands to recreate the temporary package. Save the Rust listing
below as `src/main.rs` in that package.

```sh
scratch="$(mktemp -d)"
mkdir "$scratch/src"
cat >"$scratch/Cargo.toml" <<EOF_MANIFEST
[package]
name = "plane2d-differential"
edition = "2024"
version = "0.0.0"

[dependencies]
camlib = { path = "$PWD/cam/vendor/camlib" }
serde_json = { version = "1", features = ["float_roundtrip"] }

[profile.dev.package.cavalier_contours]
opt-level = 3
EOF_MANIFEST
```

```rust
use camlib::planar::*;
use serde_json::{Value, json};

fn load(input: &Value, name: &str, options: ConstructionOptions) -> PreparedRegion {
    PlanarRegion {
        version: 1,
        units: "mm".into(),
        name: name.into(),
        components: serde_json::from_value(input["inputs"][name].clone()).unwrap(),
        boundary_error_mm: input["input_boundary_errors_mm"][name].as_f64().unwrap_or(0.),
        source: Value::Null,
    }
    .prepare(options)
    .unwrap()
}

fn perimeter(region: &PlanarRegion) -> f64 {
    region.components.iter()
        .flat_map(|c| std::iter::once(&c.outer).chain(&c.holes))
        .map(|b| {
            (0..b.vertices.len()).map(|i| {
                let a = b.vertices[i];
                let z = b.vertices[(i + 1) % b.vertices.len()];
                let chord = (a[0] - z[0]).hypot(a[1] - z[1]);
                if a[2] == 0. {
                    chord
                } else {
                    chord * (1. + a[2] * a[2]) * a[2].atan() / a[2]
                }
            }).sum::<f64>()
        })
        .sum()
}

fn main() {
    let path = std::env::args_os().nth(1).unwrap();
    let mut input: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let options = ConstructionOptions {
        tolerance_mm: input["construction_tolerance_mm"].as_f64().unwrap(),
    };
    let mut cases = input["cases"].take();
    for case in cases.as_array_mut().unwrap() {
        let a = load(&input, case["left"].as_str().unwrap(), options);
        let mut source = a.definition().boundary_error_mm;
        let result = match case["operation"].as_str().unwrap() {
            "offset" => a.offset_prepared(-case["delta_mm"].as_f64().unwrap()).unwrap(),
            operation => {
                let b = load(&input, case["right"].as_str().unwrap(), options);
                source = source.max(b.definition().boundary_error_mm);
                let operation: Boolean = serde_json::from_value(json!(operation)).unwrap();
                a.boolean_prepared(&b, operation).unwrap()
            }
        };
        let report = result.report();
        let summary = result.region().summary();
        let probes: Vec<_> = case["expected"]["probes"].as_array().unwrap().iter()
            .map(|p| {
                let point = serde_json::from_value(p[0].clone()).unwrap();
                (point, result.region().query(point).unwrap().signed_clearance_mm)
            })
            .collect();
        case["expected"] = json!({
            "arc_segments": summary.arc_segments,
            "area_mm2": summary.area_mm2,
            "backend": report.backend,
            "boundary_error_mm": summary.boundary_error_mm,
            "chord_error_mm": report.chord_error_mm,
            "components": summary.components,
            "construction_error_mm": summary.boundary_error_mm - source,
            "holes": summary.holes,
            "normalization_error_mm": report.normalization_error_mm,
            "perimeter_mm": perimeter(&report.region),
            "probes": probes,
            "quantization_grid_mm": report.quantization_grid_mm,
        });
    }
    input["cases"] = cases;
    println!("{}", serde_json::to_string_pretty(&input).unwrap());
}
```

```sh
fixture="$PWD/crates/chipwise-geom/tests/fixtures/plane2d/camlib_d05c0df.json"
nix develop -c cargo run --quiet --manifest-path "$scratch/Cargo.toml" -- "$fixture" \
  >"$scratch/regenerated.json"
```

The saved file keeps numeric tuples on one line. Compare parsed JSON when
checking the regenerated values.
