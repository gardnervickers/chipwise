# Chipwise setup sheets

`chipwise-report` turns a saved CAM job into a job overview and one setup page
per fixture orientation. It produces a self-contained, printable HTML sheet,
an ASCII text twin and the JSON model used by both renderers. The job,
readiness and verification results come from snapshot data.

Open [the manifold example](../../crates/chipwise-report/tests/fixtures/manifold/setup-sheet.html) in a browser.
Use its Print button for Letter or A4. The [text twin](../../crates/chipwise-report/tests/fixtures/manifold/setup-sheet.txt)
and [JSON model](../../crates/chipwise-report/tests/fixtures/manifold/setup-sheet.json) use the same fixture.

## CLI

From the repository root, run the crate in the development shell.

```sh
fixture=crates/chipwise-report/tests/fixtures/manifold
nix develop -c cargo run -p chipwise-report -- setup-sheet \
  --job "$fixture/job.json" --post "$fixture/post.json" \
  --verify "$fixture/verify.json" --tools "$fixture/tools.json" \
  --machines "$fixture/machines.json" --materials "$fixture/materials.json" \
  --generated-at "2026-11-27 14:02" --out /tmp/setup-sheets
```

Supply `--machines` and `--materials` to resolve profiles by ID. The default
formats are `html,txt,json`. Select a subset with `--format html,txt`, for
example. Outputs are named `STEM-setup-sheet.EXT`, with `job` as the stem
when the snapshot has no part filename. Omit `--generated-at` to use the
current local time to the minute. Current post results include the program
facts used by the sheet. For post results that lack those fields, pass
`--program FILE` for each posted NC file to read the facts from the program.
Each filename must match its name in the post result. Without a current post
the sheet uses predicted filenames and leaves posted line and size fields empty.

For an HTTP CAM server, replace the local job, post, verification and tool
arguments with the server options.

```sh
nix develop -c cargo run -p chipwise-report -- setup-sheet \
  --server http://127.0.0.1:8737 --job-id JOB_ID --out /tmp/setup-sheets
```

Server mode fetches the job, verification and tool library. Optional
endpoints may return 404. Add `--post-now` to request a fresh post using the
job's selected post settings. A missing job is an error.

## Server integration

The CAM server exposes `GET /api/jobs/{id}/setup-sheet.html`,
`GET /api/jobs/{id}/setup-sheet.txt` and `GET /api/jobs/{id}/setup-sheet.json`.
Each format is built from the same current job, post and verification
snapshot. The Post step's **Setup sheet** link opens the printable HTML.
**Download setup sheet (text)** downloads the text twin. See the
[CAM API](../API.md#verify-simulate-post-and-report).

The post response carries `files[].approachZMm` and `files[].toolNumbers` for
each setup file. Each operation section carries `bottomZMm` and its checked
`heights`, including `highest_rapid_z_mm` when the operation block contains
a work-coordinate rapid endpoint. `retract_z_mm` is the checked operation
withdrawal. Section ranges are one-based physical file lines, inclusive at
both ends. `skippedSetups` maps setup IDs to the reason each was left out.
Pass readiness notes and their `count` and `targets` through without
concatenating target detail into the note title.
Pass `generatedAt` with the report timestamp. The job supplies effective
workholding dimensions and setup origins, and each setup's `stockBounds`
and `partBounds` give the exact envelopes in its work coordinates.

## Snapshot conventions

The [report adapter](../../crates/chipwise-report/src) reads one job snapshot and its matching program evidence.

- The job is the full snapshot. Unknown fields are ignored and missing fields
  default. An operation's missing `enabled` flag defaults to true. Job,
  post and verification revisions are integers. Verification supplies a
  `current` flag, and its revision must match if supplied. A known blocker
  takes precedence over draft state. Stale post files, sections and checks
  are excluded.
- Tool, machine and material catalogs are arrays of records or objects keyed
  by ID. Operation `toolId` selects a catalog tool or supplies its numeric
  tool number (`T10` and `10` resolve to the same number). Top-level
  `toolNumber` and `toolDescription` supply the selected tool's number and
  description when present. Machine and material
  selections can be an ID or an inline record. An inline machine setting
  takes priority over the catalog. Use `toolChangeTime` in seconds.
  Operation `time` is cut/program time before tool changes. If an enabled
  operation has no time, its setup and job totals are unknown.
- The job's `settings.post` can be a post ID or a record with `id`,
  `name`, `ext` and the §8 request settings. A post file can add
  `setup`, `program` (or `programNumber`), and `bytes` (or
  `sizeBytes`). Files associate by setup ID or one-based setup number,
  then by file order. A single unassigned file for multiple setups can
  stand for the whole job. Sections and verify problems identify an
  operation by ID, with optional `setup` for repeated IDs. A section's
  `file` selects the matching NC text and otherwise defaults to the setup's
  program file. If the file
  omits its program number, per-setup O numbers are consecutive from the
  configured one. Draft filenames use the part stem and configured or
  LinuxCNC extension. The post or verify result can supply a `summary`.
- A setup can override `wcs`, `origin` and `fixtures`. The origin's
  `reference` is `stock` by default and can be `part`. Custom offsets
  are measured from the reference box minimum. For `stock.mode: "offset"`,
  unspecified offsets are zero, with `perSide` overriding `sides`.
  For box and cylinder stock the part is centred in XY and placed at the
  specified bottom allowance, defaulting to zero. Optional `stock.blank`
  describes the blank. After setup 1, `remainingStock: [x,y,z]` gives
  the total excess relative to the part bbox in setup axes, centred in XY
  and above the part in Z. Missing later stock dimensions are shown as
  unknown. A vise implies parallels and a side change implies finished
  gripping faces unless `parallels` or `finishedFaces` overrides it.
  Native snapshots supply `touchOff` and `operatorNote` for the work offset
  transition. The default later setup touches off the original blank datum
  in its new orientation. When a datum face has been machined, locate the
  original datum using the measured setup dimensions or a retained reference.
- Fixture centres, sizes and optional feature outlines are in each setup's
  WCS. Clamp height can be provided directly or as `zMax - zMin`. Optional
  `features` outlines use `center` and `size` for pockets or `dia`
  for circular outlines. Mark previous-side projections `hidden: true`.
  Put features in the setup or assign top-level features by setup ID.
  Jaw thickness and parallels in the drawing are schematic. The figure
  uses outlines and one scale for both views.
- Operation params accept value objects or bare values. Illustrated
  fields include `rpm` (`spindleRpm`), `feed` (`feedRate`), `plunge`,
  `ap` (`stepdown`), `ae` (`stepover`), `stickout`, `leaveFloors`,
  `leaveWalls`, `clearance` (`clearanceHeight`), `retract`
  (`retractHeight`), `strategy`, `pattern`, `angle` (`passAngle`),
  `linking`, `direction`, `engagementPct` (`maxEngagementPct` or
  `radialEngagementPct`), `ra`, `cycle`, `peck`,
  `toGripLimit`, `passes`, `through`, `parallelsClearX` and
  `tabs: {count,width,height,placement}`. Z bottom accepts `zBottom`,
  `bottomZ`, `zMin`, `bottom` or `depth` in params, readouts or on the
  operation. Supply a signed Z coordinate in the operation's work coordinates.
  Positive `params.depth` is a cut length in native drilling and boring ops.
  Use `zBottom` or `zMin` for a positive coordinate in params.
  Current posted sections supply the lowest Z reached by interpreted motion,
  including canned cycles, in work coordinates. The setup's Approach Z is
  the Z at the first XY positioning traverse after a tool change. The Work Z
  note shows the checked positioning, clearance and withdrawal heights when
  available, plus the highest Z reached by a rapid across the operation's NC block,
  including entry and canned-cycle rapids. Home and machine-coordinate moves
  are excluded. The first work rapid from a controller-managed position
  contributes its commanded destination Z. The JSON operation row
  exposes those values in millimetres as `safe_z_after_tool_change_mm`,
  `clearance_z_mm`, `retract_z_mm` and `highest_rapid_z_mm`.
  Readouts can also carry `powerPct`,
  `feedReductionPct`, `notes`, and `rotaryIndex` as a map of physical joint
  letters to angles in degrees.
  Indexed positions appear on the operation row and in its `rotary_index`
  JSON field. An operation's `calculationNotes` and `reason` appear in its
  Operations table. Notes may be strings or records with `text` and optional
  `status`. Readiness notes can supply `count`, `detail` and
  `targets[].text` for operation-specific notes. Verify problems can supply
  `text`, `acceptanceNote` and `nearestOp`.

## Validation

The `real-bracket`, `real-manifold` and `real-mold` fixtures were captured
from the section-8 API at `140d4a2` after current verification and a LinuxCNC
post with `split: "perSetup"`. Each contains the job, post and verification
JSON, the NC files for the recorded ranges, and fixed-time HTML, text and JSON
goldens. Update the goldens after an intentional rendering change.

```sh
UPDATE_GOLDEN=1 nix develop -c cargo test -p chipwise-report --test setup_sheet
nix develop -c cargo test --workspace
```

With Playwright and its Chromium browser installed, run the print check over
any tree of rendered HTML sheets. The optional last argument saves the PDFs.

```sh
node cam/report/tests/print-check.mjs crates/chipwise-report/tests/fixtures
```
