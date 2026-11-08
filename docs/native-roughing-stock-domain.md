# Native roughing stock domain

The large sample overhang was present in accepted native motion and posted NC. It was not a display transform problem. The pinned camlib rougher expanded its stock construction rectangle by `4 * (cutter_radius + radial_allowance + max(orbit_radius, cutter_radius)) + target_guard`, then used the expanded rectangle as a clearing target as well as an entry/clearance source. Omitting provably empty complete cuts did not remove long intersecting guides or their navigation routes.

The stock-domain patch separates those purposes. Raster, offset, and adaptive `disk_front` guides are generated from possible contact with the original stock. Before ordinary cutter erosion, their source is intersected with the stock rectangle expanded by twice the guide sweep radius, the allowance, source uncertainty, and numerical guards. One radius accounts for possible stock contact and one for the subsequent cutter erosion. Adaptive coarse and fine guides use their own cutter-plus-orbit sweep radius. The larger original source remains authoritative for whole-tube, component, entry-disk, and route admission. Nearby stock-face entry proposals undergo those existing checks. Fixture and evolving-stock verification still check emitted motion independently.

Nominal residual targets apply the part allowance before intersecting original stock, so the original stock boundary is not treated as a wall that retains an allowance. These reports remain geometric estimates; actual remaining material is still unverified where no independent material target is configured.

Development adaptive `stock_front` retains its prior full guide/entry domain. Its coverage driver uses the initial seed to select that domain, so applying this optimization there would break a previously completing path. Its report explicitly says the optimization is unavailable. Its existing four-layer frustum completion, continuous retained-solid, coverage, and stock quality test still passes. This strategy is not claimed to have the bounded air-cut optimization.

## Canonical recorded sample

The matched input is the accepted MAX recording with automatic em12 selection, 104 × 64 mm stock, and the unchanged three-body nominal vise. The baseline native source reproduces its recorded NC byte for byte.

| Measurement | Baseline source267 | Corrected native |
| --- | ---: | ---: |
| Total source/NC motions | 4,970 | 296 |
| Roughing source motions | 4,818 | 144 |
| Roughing G1 endpoint X range, mm | −42.913 to 146.913 | −10 to 117 |
| Roughing G1 endpoint Y range, mm | −39.916 to 84.334 | 8.334 to 55.666 |
| Provably outside-initial-stock straight fed distance, mm | 3,496.745 | 122.546 |
| Provably outside-initial-stock straight fed blocks | 2,382 | 12 |
| Uncertain fixture motions | 0 | 0 |

The straight-distance metric excludes arcs and only counts complete line blocks whose XY bounding box misses the initial stock expanded by the actual 6 mm cutter radius. It is a conservative measure of air travel, not an engagement calculation.

The corrected native `Cut` role has X endpoint range approximately −6.000460 to 110.000460 mm. X117 belongs to an admitted stock-edge plunge and link: the selected entry center is X114, its entry radius is 3 mm, and the complete 9 mm seed disk is clear of original stock. Real entry and navigation motion remains visible.

Every observed checked source motion was replayed with its exact assembly, original sweep parameters, and unchanged 0.26 mm stock grid. All **98,800 final cell lower and upper bounds are exactly equal** between the baseline and corrected native runs. The deliberately unsafe stock-on-vise-floor scenario also preserves all 98,800 bounds and the same drilling refusal, blocked suffix, and export block. The comparison excludes generation numbers, which count the different motion sequences.

The separate explicit-em6-facing/automatic-em12-roughing replay workload changes from 5,001 to **327** source/NC motions, with operation endpoints `[70, 215, 235, 314, 327]`. Its corrected native NC SHA-256 is `e669dced78ec3ce0066011e2ad36c4e4049b323b4f9f4bf6733a96db262613ad`. This is a different workload from the 296-motion automatic-tool recording.

## Regression contracts and verification

Historical Python NC remains unchanged in `tests/fixtures/rust-golden/`. Plan and manifest parity retain those historical contracts. Exact corrected-native NC references, input/source/patch hashes, and generation provenance are in `tests/fixtures/native-stock-domain/`; the native NC parity tests compare those files byte for byte and retain fixed operation endpoints.

Focused native checks include:

- Raster, offset, and adaptive disk-front roughing, both directions: independent whole-curve retained-part column oracle, every stock cell, exact stock edges/corners, and cutting-role bounds.
- Smaller raster and offset committed-stock rest roughing: coverage, allowances, and contour direction.
- Enclosed stock-edge-only entry, tool reach, and preflight refusal behavior.
- Development stock-front saved-frustum completion and quality, including the explicit optimization limitation.
- Both corrected native NC references.

These are source and nominal-model checks. Fresh browser/WASM artifact verification, live Fusion behavior, controller execution, physical setup, and machining acceptance are separate evidence.
