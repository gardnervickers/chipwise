# Chipwise CAM API

The server binds to `127.0.0.1`. It serves the workbench at `/` and the following JSON endpoints under `/api`. Numeric dimensions are in millimetres, spindle speeds in RPM, and linear feeds in mm/min. The API receives STEP bytes by upload and keeps a bounded cache of analyzed parts. Re-upload a STEP to restore it to the cache after a restart or eviction.

| Method and path | Request | Response |
| --- | --- | --- |
| `POST /api/parts` | Raw STEP with `Content-Type: application/step` and optional `X-Filename` header or `filename` query parameter. Also accepts multipart form data with a `file` field. | `part_id`, `sha256`, `filename`, bounding box, feature summary, and mesh positions, indices and face ranges. |
| `GET /api/catalog` | None | `materials`, `machines`, `postprocessors` with their option schemas, `tool_library` and `operation_kinds`. |
| `POST /api/plan` | `{part_id, job?}` | Updated `job`, `plan`, setup `programs` with display motions, `operation_outcomes`, `warnings`, and `export` with `eligible` and `blocking_reasons`. |
| `POST /api/simulate` | `{part_id, job?}` | Per-setup stock summary, removal timeline, problems and leftover information. |
| `POST /api/post` | `{part_id, job?, postprocessor?, options?}` | `files` with `name` and `text` for each setup, plus `warnings` and per-setup `checks`. Explicit options take precedence over the job options and are applied before recalculating and checking. |
| `GET /api/jobs/{part_id}` | None | Saved job or HTTP 404. |
| `PUT /api/jobs/{part_id}` | Job object | The saved job, with its STEP fingerprint filled in. |

`part_id` is the lowercase SHA-256 of the original STEP bytes. Uploads are limited to 32 MiB and JSON requests to 2 MiB. CAM calculations are serialized and a concurrent calculation can receive HTTP 503. Validation or blocked export returns HTTP 422 with an `error` string and an optional `details` value. A blocked plan can still be previewed and simulated. Export eligibility covers both the geometry checks and the selected post's readback. A post error returns no files.

With `serve --workspace DIR`, jobs are saved atomically as `DIR/<part_id>.job.json`. With no workspace they are kept in memory for the life of the server. Keep the original STEP alongside your downloaded `<part>.job.json` for the CLI.

## Job JSON

Omit `job` or pass an empty object to use the default job. It uses 6061 aluminum, the generic LinuxCNC mill and LinuxCNC post, stock extending 2 mm on each X/Y side and 1 mm on each Z side of the part, and automatic setups starting from the top. A saved job can be used by both the HTTP API and the CLI. Supplying its STEP hash checks the association before planning.

```json
{
  "step": {"filename": "bracket.step"},
  "units": "mm",
  "material": "aluminum",
  "machine": "generic-vmc-linuxcnc",
  "postprocessor": "linuxcnc",
  "post_options": {"program_name": "Bracket", "comments": true},
  "stock": {"kind": "offsets", "min": [1, 1, 0], "max": [1, 1, 1]},
  "setups": [
    {"id": "top", "side": "top", "work_offset": "G54",
     "origin": {"reference": "part", "xy": "center", "z": "top"}}
  ],
  "fixtures": [],
  "operations": [],
  "coolant": "off"
}
```

- Stock can use six offsets from the part bounding box, a size vector, or explicit minimum and maximum vectors. Offset values are positive quantities extending out from their respective stock face.
- A setup references part or stock, one of the four XY corners or the XY center, and its top or bottom Z. A top/bottom setup pair is posted as separate programs.
- Fixture boxes use part coordinates and carry `min`, `max`, `label`, and a `kind` of `clamp`, `vise`, or `keepout`.
- `tool_library` supplies tools and an `only_use_these` flag. The catalog returns the default library.
- Operations are keyed by stable `id`. `calculated` and outcome data are refreshed when a job is planned. Edit changed cutting fields in `overrides` and delete those keys to reset them. Preserve `enabled` and `order` for a reproducible plan.
- The catalog describes LinuxCNC's program label, work offset, coolant, retract, tool-change policy, line numbering and comments. The checked machine clearance remains in work coordinates.

## Simulation and export

Each simulation setup contains its `setup` ID, the final `stock` heightfield, `removed_material_timeline` motion IDs, `leftover` statistics and `problems`. Each problem carries `kind`, `op_id`, `move_index`, `xyz`, `depth_mm`, and `message`. The move, position, and depth can be null for a finding that spans a region or refers to an operation refusal. Positions are in the setup's work frame. The stock summary reports a height range where the sweep and target geometry cannot determine a single exact height.

Gouge and leftover summaries compare final stock against the part mesh's height envelope in each setup, including setups with no generated operations. These setup-level findings have an empty `op_id`. A comparison that exhausts its work budget reports `partial`.

Refused operations retain their stable ID and reason. The planner continues with the other operations and blocks export until active refusals and any other blockers are resolved. A LinuxCNC file gets a separate readback check for its rounded motion blocks. Machine-specific work offsets, tool lengths, workholding and changer travel still require controller-side verification.

## Local example

```sh
base=http://127.0.0.1:8790
curl -fsS -F file=@cam/samples/bracket.step "$base/api/parts" > part.json
python3 -c 'import json; print(json.dumps({"part_id": json.load(open("part.json"))["part_id"]}))' > request.json
curl -fsS -H 'Content-Type: application/json' --data-binary @request.json "$base/api/plan" > result.json
curl -fsS -H 'Content-Type: application/json' --data-binary @request.json "$base/api/post" > posted.json
```
