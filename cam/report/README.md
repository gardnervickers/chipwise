# Chipwise setup sheets

`chipwise-report` turns a saved CAM job into a job overview and one setup page
per fixture orientation. It produces a self-contained, printable HTML sheet,
an ASCII text twin and the JSON model used by both renderers. The job,
readiness and verification results come from snapshot data.

Open [the manifold example](examples/manifold-setup-sheet.html) in a browser.
Use its Print button for Letter or A4. The [text twin](examples/manifold-setup-sheet.txt)
and [JSON model](examples/manifold-setup-sheet.json) use the same fixture.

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
when the snapshot has no part filename. Omit `--generated-at` to leave the
timestamp unspecified. Older post results produce draft pages with predicted
filenames and empty line and size fields unless the job has a blocker.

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

Add `GET /api/jobs/{id}/setup-sheet.html`, `GET /api/jobs/{id}/setup-sheet.txt`
and `GET /api/jobs/{id}/setup-sheet.json` to the server. For each request,
assemble one `ReportInput` from the job and available snapshots, run
`build_model` once, and call the requested renderer. Use
`render_html_with_text_link(&model, "setup-sheet.txt")` for the server HTML.
Serve `text/html; charset=utf-8`, `text/plain; charset=utf-8` or
`application/json` respectively. The Post step's **Download setup sheet
(text)** link should use the `.txt` route.

## Snapshot conventions

The input adapter uses section 8 of the [CAM design spec](../design/design-spec.md).
These conventions cover details its sketch leaves open.

- The job is the full snapshot. Unknown fields are ignored and missing fields
  default. An operation's missing `enabled` flag defaults to true. Job,
  post and verification revisions are integers. Verification supplies a
  `current` flag, and its revision must match if supplied. A known blocker
  takes precedence over draft state. Stale post files, sections and checks
  are excluded.
- Tool, machine and material catalogs are arrays of records or objects keyed
  by ID. Operations use a catalog tool ID or its numeric tool number
  (`T10` and `10` resolve to the same number). Machine and material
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
  operation by ID, with optional `setup` for repeated IDs. If the file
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
- Fixture centres, sizes and optional feature outlines are in each setup's
  WCS. Clamp height can be provided directly or as `zMax - zMin`. Optional
  `features` outlines use `center` and `size` for pockets or `dia`
  for circular outlines. Mark previous-side projections `hidden: true`.
  Put features in the setup or assign top-level features by setup ID.
  Jaw thickness and parallels in the drawing are schematic. The figure
  uses outlines and one scale for both views.
- Operation params accept value objects or bare values. Illustrated
  fields include `rpm`, `feed`, `ap`, `ae`, `zBottom`, `stickout`,
  `clearance`, `retract`, `pattern`, `angle`, `linking`,
  `direction`, `engagementPct`, `ra`, `cycle`, `peck`,
  `toGripLimit`, `passes`, `through`, `parallelsClearX` and
  `tabs: {count,width,height,placement}`. For setup clearance and
  retract the sheet shows the highest enabled values. Readouts can carry
  `zBottom`, `powerPct`, `feedReductionPct` and `notes`.
  Notes may be strings or records with `text` and optional `status`.
  Verify problems can supply `text` and `acceptanceNote`.

## Validation

Update fixture snapshots after an intentional rendering change.

```sh
UPDATE_GOLDEN=1 nix develop -c cargo test -p chipwise-report --test setup_sheet
nix develop -c cargo test --workspace
```

With Playwright and its Chromium browser installed, run the print check over
any tree of rendered HTML sheets. The optional last argument saves the PDFs.

```sh
node cam/report/tests/print-check.mjs crates/chipwise-report/tests/fixtures
```
