# Chipwise Lab

The Lab opens oracle cases from the `chipwise_camcheck::cases()` registry. It needs no STEP upload or CAM job. Select a case or filter the list by tag. The URL fragment identifies the case and can be shared.

## Live

From the repository root, with the pinned CAM sources materialized as described in the repository README:

```sh
nix develop -c cargo run --release --locked -p chipwise-cam-server -- serve --port 8737
```

Open `http://127.0.0.1:8737/lab/#coupon/pocket-box/flat6` or use the **Lab** link in the workbench header. The scene loads independently of the report. Fast is the default tier. The first report run can take several seconds, and Full can take longer. The server runs the oracle on a blocking worker and shares in-flight and completed results for the same case, tier and build. The case badge shows the most recently completed verdict in that server process.

## Static

From the repository root:

```sh
nix develop -c cargo run --release --locked -p chipwise-camcheck -- \
  lab --out cam/lab/.cache/lab-data --tier fast
nix develop -c python3 -m http.server 8737 --bind 127.0.0.1 --directory cam
```

Open `http://127.0.0.1:8737/lab/?data=.cache/lab-data/#coupon/pocket-box/flat6`. Repeat `--case ID` to export a subset and use `--tier full` to include the additional setups. A failed acceptance verdict is included in the export. CLI errors indicate that the export could not complete. Serve the page and data over HTTP(S). For a data URL on another origin, that server must permit browser reads via CORS.

## Inspect a case

- **Scene and replay** show the target, workholding, stock and part-frame poses. Cutting is solid blue. Links and leads are amber dashes, and rapids use short red dashes. Green ticks show the axis on tilted and changing-axis spans. Drag to orbit, Shift-drag to pan and scroll to zoom. Select a move to read the canonical operation, span, item, kind and tags. The tool advances using nominal program seconds with the resolved cutter, shank and holder envelope.
- **Machine view** plays the lowered TCP program at its estimated joint-rate-limited timing. The fixture, stock and paths ride with the table, and the tool and spindle nose follow the carriage and any head stages. Joint readouts use mm and unwrapped degrees. Amber readouts flag values in the last 5% of limited travel. Use **Jump to machine event** to inspect tool changes and clearance moves. The lowered clearance paths are amber and rewinds are pink. Both views share the playhead by canonical source, and the stock holds through extra machine alignment and rewind moves. Machine scrubbing and playback use a half-resolution canvas and restore full resolution when motion pauses.
- **Stock** starts from the initial blank. When the report and its removal-time volume arrive, scrubbing or playing advances the stock through the same WebGL2 volume renderer used by the workbench. If the browser can render meshes but cannot use the 3D texture, it shows a final stock mesh derived from the volume and keeps the tool animated. The Lab samples the rendering volume at 60 voxels along the longest dimension. The gates retain the oracle tier's own pitch.
- **Gates** show the value, inclusive upper or lower limit, units, verdict and change from the baseline gate with the same name, metric and bound direction. Click an available location to focus the part view and highlight its reference move, span or operation. Spatial witnesses can exist without a canonical source.
- **Mutation proof** lists each deliberate break, the failed gates and the expected witness windows. Matched witnesses show where the break was caught. Select a witness to inspect its point and the corresponding source on the reference path.
- **Transforms** list the named setups and their gates in the Full tier. Witness coordinates are mapped back to the reference part frame.
- **Reference comparison** shows the paired metrics and an optional path and final-stock overlay. The browser test fixture carries a synthetic comparison.

## Data contract

Current top-level JSON responses carry Lab `schema_version: 2`. The browser also loads version 1. The nested report and baseline retain the camcheck `CaseReport` schema.

| Resource | Live GET | Static relative to `data` |
| --- | --- | --- |
| Index | `/api/lab/cases` | `index.json` |
| Scene and timeline | `/api/lab/cases/{id}` | `cases/{id}/case.json` |
| Report and volume metadata | `/api/lab/cases/{id}/report?tier=fast\|full` | `cases/{id}/report.json` |
| Volume bytes | `/api/lab/cases/{id}/volume?tier=fast\|full` | `cases/{id}/volume.bin` |

Encode the full case ID as one URL segment for live calls. Static files use the slash-delimited ID as a directory path. The index's `cases` entries contain `id`, `title`, `tags`, nullable `passed` and the tier of a known verdict. Its optional top-level `tier` identifies the static report tier.

The scene bundle records `case_id`, title, tags, stock shape, resolved tools, `part`, named `fixtures` and `face_sets`. Meshes carry flat XYZ `positions` in mm, flat triangle indices and, when available, `face_ids` per triangle. Tool envelope lengths and diameters are in mm. `transform_frames` maps each named setup to a row-major affine matrix that takes its witness points back to the reference part frame.

Barrel tools include a `revolved` object whose `profile.segments` are the catalog assembly's directed lines and arcs in radial/axial millimetres measured from the programmed tip. The parallel `components` array identifies the cutter, neck, shank or holder. Lab and the workbench use that geometry for the displayed tool assembly.

`timeline` is a compact projection of the canonical document through `sweep::motion`. Each row contains twelve `poses` floats in start tip, start axis, end tip, end axis order, two `times` in seconds, one `tool` number and one `source` index into `sources`. The one-based simulator line is the row index plus one. A source carries `op_id`, zero-based `span` and `item`, `kind` and the canonical `tag`. `total_s` includes event gaps. The browser holds the prior pose through a gap after motion begins.

The optional `machine` block carries the profile name, row-major `work_from_part` matrix and linear `work_offset` from work space to machine space. `joints` lists installed addresses and physical limits. Continuous joints have null limits. `rotaries` lists table stages followed by head stages, innermost first on each side. Each stage has a zero-angle unit axis, sign, pivot and side. Table pivots are in work space. Head pivots are relative to the zero-angle gauge point.

Each machine move carries `times` in lowered seconds and corresponding `part_times` in canonical playback seconds. `from` and `to` give absolute machine joints in XYZABC slot order, with mm for the gauge carriage and physical, unwrapped degrees for installed rotaries. `tcp_from` and `tcp_to` give the commanded tip in the part frame, with an optional `arc` giving its center, normal and sweep in radians. Between exported endpoints, TCP interpolates the tip and rotaries and compensates the linear axes using the chain and the move's `gauge_length`. The move also carries its tool number, source and optional reposition reason and rewind flag. `events` timestamps repositions and tool changes in lowered seconds. `total_s` includes dwell gaps.

Each display body carries the name, `clearance_mm`, mount and triangulated `mesh` used by the collision checker. A body follows its fixed, linear or rotary link in the zero-angle frames. The `table_linear` flags assign the X, Y and Z carriage components to the table side. The `spindle_nose` cylinder starts at the gauge point. The report and removal-time volume use the canonical sweep. If lowering fails, the scene carries `machine_error` and still offers part replay.

The report envelope contains `report`, optional `baseline`, optional `volume` metadata and diagnostic strings `baseline_error` and `volume_error` when applicable. `volume` uses the shared simulator's `dims`, `min`, `max` and `timeScale` schema. Its binary has four bytes per voxel in three successive planes, with X varying fastest. The planes are little-endian 16-bit removal time, 8-bit operation index and 8-bit material classification.

The Lab reads metrics from `cam/acceptance/metrics` relative to the source worktree. Set `CHIPWISE_LAB_METRICS` to use another directory. With a WP-08 `strategies.json` mapping, it looks up `<group>/<case-id>.<tier>.json`, then `<group>/<case-id>.json`. It also supports `<case-id>.json` directly under the metrics root. A missing baseline displays “no baseline.” WP-08 owns metrics baseline updates. Restart the live server or regenerate the static export to refresh the baseline snapshot.

The optional `comparison` block in the scene contains `toolpath.positions` as flat XYZ line-segment pairs, `metrics` entries with `metric`, `unit`, nullable `lab` and `reference` numbers, and optional `final_stock` in the same mesh format. Its geometry uses the reference part frame.

## Visual regression

From `cam/lab`, run `nix develop ../.. -c npm run lab` to check the fixture. Set `CHIPWISE_LAB_DATA` to an exported directory or `CHIPWISE_WEB_URL` to a running workbench URL. Use `CHROMIUM_PATH` for an installed Chromium or Chrome and `CHROMIUM_SINGLE_PROCESS=1` on runners that restrict Chromium helper processes. The captures use a fixed viewport, device scale of 1, fit-to-part camera and exact start, half-time and end playheads. Linux uses SwiftShader. The panels capture includes the gate and mutation evidence.

The script compares against `tests/lab-baseline/<case-id>/{start,middle,end,panels}.png`. It counts pixels with any channel error above 14 and allows up to 0.2% differing pixels at the same dimensions. Captures, mismatch images and `summary.json` go to `CHIPWISE_LAB_RESULTS` or a reported temporary directory. Inspect the images and run `nix develop ../.. -c npm run lab -- --update` to accept intentional changes.

To regenerate the three-coupon capture fixture from the repository root, run:

```sh
lab_fixture_metrics=$(mktemp -d)
CHIPWISE_LAB_METRICS="$lab_fixture_metrics" nix develop -c cargo run --release --locked \
  -p chipwise-camcheck -- lab --out cam/lab/tests/lab-fixtures --tier fast \
  --case coupon/helical-groove/ball4 --case coupon/pocket-box/flat6 --case coupon/sphere-cap/ball6
nix develop -c node cam/lab/tests/lab-fixture.mjs
rmdir "$lab_fixture_metrics"
```

The Node step adds the synthetic comparison to the pocket case. The comparison rendering is exercised separately from the shared reference frames so the same images can validate live and static serving. Start the live server with an empty `CHIPWISE_LAB_METRICS` directory when comparing against these no-baseline fixture images in a checkout that has tracked metrics.

### Machine replay checks

From the repository root, export the three profiles used by the browser checks.

```sh
nix develop -c cargo run --release --locked -p chipwise-camcheck -- \
  lab --out /tmp/chipwise-lab-data --tier fast \
  --case coupon/helical-groove/ball4 --case coupon/pocket-box/flat6 \
  --case coupon/turbine-blade/ball4
cd cam/lab
CHIPWISE_LAB_DATA=/tmp/chipwise-lab-data nix develop ../.. -c npm run lab -- --machine
```

Use `CHIPWISE_WEB_URL` in place of `CHIPWISE_LAB_DATA` to check live serving. The checks compare sampled poses on the single-table, table-table and head/table profiles and verify a clearance turn and clock synchronization. The blade scrub benchmark reports CPU submission time, time through WebGL completion and animation-frame intervals in Chrome. It writes the timing summary and two captures under `CHIPWISE_LAB_RESULTS`.
