# ER-M100 Compact SMW Adapter CAM example

This is Gardner's real adapter assembly for the STEP-to-CAM example. `assembly.step`
is a byte-for-byte copy of `ER-M100 Compact SMW Adapter - CAM.step`, exported from
Fusion on 2026-11-07. Its SHA-256 is
`87004aacabc1093803c1157b70a1092a870f05839a795eb6581bc5b7cd2fdd15`.
It contains the intended part, stock, and workholding in their original assembly
placements. It is unrelated to the Fusion cutting-data panel.

## Files and explicit roles

- `assembly.step`: unchanged source assembly, including names, placements and colors.
- `target.step`: geometry-only native STEP derivative of **Model:1**, the machining
  target. One solid, 54 faces; this is the file to use for a target-only import.
- `stock.step`: separate geometry-only derivative of **Stock:1**, one box solid.
- `fixtures.step`: separate geometry-only derivative of **Fixture:1**, retaining
  seven placed solids, including both occurrences of the insert bar.
- `manifest.json`: source hashes, role selectors, measured bounds and scope limits.
- `assembly-inventory.json`: every assembly node's local/world transform, color,
  world bounds, and each leaf's native solid/face/volume measurements.
- `native-export-receipt.json` and `frozen-import-receipt.json`: the native STEP
  roundtrip measurements and exact frozen Specify artifact import results.
- [Known R4 CAM refusal](cam-refusal-r4.md) and `cam-refusal-r4.json`: the separate
  generation attempt, exact failure and frozen source/kernel identities.

The derivatives use native OpenCascade `STEPControl_Writer` on the selected
world-placed B-reps. They do not reconstruct or approximate the part. Their STEP
product names are generic exporter names; roles and original selectors belong to
the manifest. Colors/material labels remain in the original assembly and inventory.
No alloy or cutting-data profile is inferred from those labels.

| Role | Original selector | World size (mm) | World minimum (mm) | World maximum (mm) |
| --- | --- | --- | --- | --- |
| Target | `Model:1` | 164 × 99 × 15 | (-172.66005, -74.9, 107.33) | (-8.66005, 24.1, 122.33) |
| Stock | `Stock:1` | 170 × 105 × 24 | (-175.66005, -77.9, 100.33) | (-5.66005, 27.1, 124.33) |
| Fixtures, seven solids | `Fixture:1` | 660.4 × 228.6 × 53.6575 | (-330.2, -139.7, 50.8) | (330.2, 88.9, 104.4575) |

All geometry uses millimetres. The source's 14 global 3D contexts reference the
same millimetre/radian/steradian unit definitions. Native inspection found nine
solid occurrences and eight distinct solid definitions; all nine solids are valid.
The fixture plate has 819 faces, compared with the target's 54. Selecting a target
by largest face count is inappropriate for this assembly.

## What the frozen R4 backend demonstrates

These results belong to the retained R4 source/site. They do not qualify any later
R5 or Offset-strategy candidate.

The unchanged frozen Specify WASM on preview 8806 refuses the complete assembly:
`uniform-file-units-v1: requires exactly one global 3D context, found 14`.
The original file's Specify numeric part IDs are therefore unavailable. No unit
admission rule was relaxed for this sample.

The native single-shape `target.step` derivative has one global 3D context and
passes that same frozen extractor as part `0`, with 54 faces and resolved mm units.
`stock.step` also passes as a separate six-face part. These are separate source
hashes; the assembly's hash must never be substituted for the target derivative's
extraction binding. The fixture derivative is retained as separate role geometry;
it is not connected to planning or collision checking.

At native B-rep precision, these explicit options for the principal-axis planner's
first **top** setup reproduce the supplied stock box dimensions and offsets:

```json
{"margin": 3, "top_stock": 2, "bottom_stock": 7, "rough_from": "top"}
```

This is equivalence to the measured box, not automatic stock-body adoption. At
native B-rep precision with the planner's stock-corner convention, that setup has identity rotation,
`origin_model = [-175.66005, -77.9, 124.33]`, and setup-local stock
`min = [0, 0, -24]`, `max = [170, 105, 0]`. The part's assembly placement is already
baked into the target derivative. Apply the same model-to-setup transformation
to stock and fixtures; do not re-center any role independently.

The frozen extractor serializes mesh coordinates and `mesh.bbox` at four decimal
places. Its measured target/stock mesh-bound discrepancy from the native B-reps is
0.00005 mm; the target bbox's X limits are `[-172.6601, -8.6601]`. The current
planner reads that bbox, so these options predict origin X `-175.6601` for this
snapshot, 0.00005 mm below the native value. This precision boundary is recorded
separately from the native export's 0.000001 mm roundtrip check; exact B-rep
equivalence does not claim bit-identical snapshot coordinates.

The published backend source inspected for this sample is the frozen
`chipwise-tool-machine-candidate-20261107-r4/source/stepcam` tree, associated with
preview 8806. The primary checkout currently also contains a different, older
browser implementation under root `apps/` and `packages/`; its capabilities do
not describe this frozen preview.

The published planner offers six principal orientations. It synthesizes later
setup stock independently and does not verify continuous stock transfer between
setups. Its worker auto-selects the part with most faces and has no assembly-role
selector. Its native checks do **not** check this assembly's fixtures. Importing
`target.step` establishes target extraction only; it does not establish completed
CAM generation, fixture clearance, Fusion agreement, or machining acceptance.

A later isolated generation attempt on this same frozen R4 kernel used
`target.step`, `margin=3`, `top_stock=2`, `bottom_stock=7`, `rough_from="top"`,
and the illustrative library's existing `second_side=true`. It returned
`status="refused"`, zero programs and this error prefix:

```text
setup top: constructed region failed topology validation: component 0, boundary 1: ring 0 needs at least three points
```

The full error and effective library/options are retained in
[`cam-refusal-r4.json`](cam-refusal-r4.json); the
[plain regression report](cam-refusal-r4.md) identifies the exact R4 source cohort,
CAM WASM and extractor pair. Import acceptance therefore does not imply successful
CAM generation for this target. This documentation records the refusal without
investigating or repairing it, and no newer strategy candidate was tested here.

## Fusion comparison still needed

This AP214 geometry export includes assembly placements and source material labels.
It does not encode Fusion's CAM setup WCS, machining-target/stock/fixture assignments,
setup sequence, remaining-stock transfer, operation strategies and ordering,
tool/holder definitions, cutting data, heights, tolerances, allowances, post settings,
or generated toolpaths. The original names provide role evidence, not CAM metadata.

The Fusion reference can supply those values read-only, especially the actual WCS
origin/axes, selected bodies per setup, stock mode/offsets, tool/holder geometry,
operation list and generated comparison paths. Assembly transforms are not a
verified Fusion WCS. No live Fusion, controller, or machine state was changed.

The next backend sample acceptance step is to reproduce the recorded R4 refusal
with the hash-bound target and explicit stock options, then establish fresh,
complete generation evidence for any proposed correction or strategy change.
Fixture-aware generation needs its own supported geometry/scene binding
and validation. Preserve the full assembly for that work; do not reuse the generic
plate sample's vise dimensions, claim fixture avoidance from a rendering, or adopt
the fixture plate as the part.
