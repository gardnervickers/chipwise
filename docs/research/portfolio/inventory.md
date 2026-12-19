# Workbench operation and option inventory

Captured from the NixOS integration checkout at `f41b927b7b33c922b3e4bf07b8ab387d64ba8383`. Server binary SHA-256 `66ebaf008b162f80a64c030911a2635d66dc9e14cd83bde7b510047c46e2e05e`. The audit used an empty configuration directory, a scratch workspace and an ephemeral loopback port.

- [inventory.json](inventory.json) contains the native kind registry, client mappings, picker status, machine eligibility scenarios, command methods and cycles, hole recipes, operation and setup routes, feature target contracts, height slots and references, and full field records. Each operation's `schema.fields` contains zero-based indices into `fieldDefinitions`.
- [inventory-fields.tsv](inventory-fields.tsv) has one row per operation field, including hidden fields. It gives the client and native keys, label, inspector step and tier, editability, enumerated values, and visibility predicate. The JSON also retains field defaults, units, editor types, and picks.
- [inventory.mjs](inventory.mjs) reproduces both files from the live manifest and the checked-out native registry. It runs the workbench's actual picker model against the captured manifest.

## Direct picker and registered choices

| Picker command | Rows in the unfiltered picker |
| --- | --- |
| Face stock | Face |
| Clear material | Adaptive Wavefront, Wrapped pocket, Rotary rough |
| Finish faces | Flat finish, Finish walls, Parallel finish, Waterline finish, Steep and shallow, Scallop finish, Pencil finishing, Rest finishing, Swarf flank finish, Rotary finish |
| Profile | Contour |
| Mill slot | Slot |
| Machine holes | Spot drill, Drill, Peck drill, Helical bore, Ream, Counterbore |
| Thread | Tap, Thread mill |
| Chamfer | Chamfer / deburr |
| Trace | Trace, Wrapped engraving |

There are 28 native kinds, 29 client manifest kinds, and 27 direct picker rows. The 28th authored method is withdrawn `restRough`. Client `drilling` maps to the same authored command and method as `drill` but keeps a different native planner. In the picker, Drill, Peck drill and Helical bore all map to native `holes`. The separately registered native `bore` is intentionally unlisted. The native and client aliases matter when comparing recipes, saved jobs and runtime plans. [Native kinds](../../../crates/chipwise-cam/src/engine/spec/kind.rs) · [Strategy mappings](../../../crates/chipwise-cam/src/engine/spec.rs) · [Authored methods](../../../crates/chipwise-cam/src/engine/spec/commands.rs)

The model left all 27 rows listed on three axes and disabled the four rotary methods. Turning rigid tapping off also disabled Tap. With A or A+C, the model enabled all rows on a rigid-tap machine. This test covered only picker eligibility. The picker evaluates rotary axis count and the tapping flag. Operation target, chart, axis mode, physical limits and release still apply. Fits and search further narrow the displayed set. [Picker model](../../../cam/workbench/contracts/adder.js) · [Manifest eligibility](../../../cam/workbench/contracts/manifest.js)

The three hole recipes are “Spot, drill”, “Spot, drill, ream” and “Spot, drill, tap”. Each adds an ordered set of separately editable operations. The manifest includes the reamer pilot constraints and the tapping recipe's thread restriction.

## Shared and hidden fields

The manifest contains 605 operation field occurrences across 29 client kinds. Of these, 77 are hidden, 446 are potentially editable, and 82 are potential readouts. Forty-one of the potential controls or readouts have a visibility predicate. The inspector also requires a value for read-only fields and makes additional geometry-dependent decisions, such as when the containment rectangle yields to a boundary. These counts describe schema entries and include the two client kinds outside the direct picker. [Inspector grouping](../../../cam/workbench/src/app/inspect.ts) · [Field predicates](../../../cam/workbench/contracts/fields.js)

Tool, stickout, spindle, coolant and compound heights are in every schema. Cutting feed appears in 28 and separate plunge in 23. Cycle operations use the feed row as Plunge. Operation coolant is a calculated readout. Job coolant has a separate editable field. Height slots and datum references come from each operation's `schema.heights`. The compound editor supplies Automatic, minimum and full retraction where the slot block supports retraction, and a drill-tip breakthrough toggle where supported. Boundary adds its own source and cutter-reference choices in the shared widget. Those sub-controls do not each occupy a manifest field. [Operation presentation](../../../crates/chipwise-cam-server/src/workbench.rs) · [Compound controls](../../../cam/workbench/contracts/compound.js) · [Compound rendering](../../../cam/workbench/src/ui/fields/Compound.tsx)

The visible Rotary Finish choices include around/along layout, independent start/end reference and one-way/zig-zag linking. Its native Extent accepts `picked` and `full_turn`, while the inspector hides the field with Picked faces as default. The manifest test names the slow full-turn ring path as the reason. Hidden payloads also include explicit thread handedness on Tap and Thread Mill, pilot diameter on canned-cycle Drilling, and Adaptive's chain-containment values. Adaptive still exposes `levelFirst`, `depthFirst`, and `compare` through Pocket traversal. A blank choices list on a hidden field can mean the serializer deliberately omitted an underlying enum. [Setting declarations](../../../crates/chipwise-cam/src/engine/spec/settings.rs) · [Schema serialization](../../../crates/chipwise/src/config/catalog.rs) · [Hidden extent test](../../../crates/chipwise-cam-server/src/workbench.rs)

## Differences found

- **Rest Roughing still leaks through feature selection.** The direct picker suppresses `restRough` and the stock-left follow-up explicitly skips it after clearing. On `cam/fixtures/coupons/holes.step`, the live proposal API returned `restRough` as available and suggested for `face-0`, and available under Other toolpaths for `holes:6`. The feature proposal provider iterates the manifest kinds and checks their availability. The withdrawal is carried by the authored method row, so this path misses it. Its draft trial passed on both picks. No resulting rest toolpath was run for this check. [Withdrawal policy](../../../crates/chipwise-cam/src/engine/spec/picker.rs) · [Feature proposal provider](https://github.com/gardnervickers/chipwise/blob/09eda806d0838faa4be346cb72e9c558cb64028b/crates/chipwise-cam-server/src/workbench/proposals.rs)
- **Drill has two feature proposals for one hole.** On `holes:6` the same API returned both `drill` and `drilling` available and suggested. The direct picker gives one Drill row for native `holes`, and the client mapping gives `drilling` the same command/method for authored editing. This audit did not compare their path generation. [Authored methods](../../../crates/chipwise-cam/src/engine/spec/commands.rs)
- **Two advertised enum lists have a disabled control.** The live manifest lists Spot cycles G81/G82 while marking Spot's cycle field non-editable. The authored command also sends those values, and the picker model selects a method without rendering its cycle array. Contour's visible Finish stepdown mode lists Full depth/Value with `editable:false`; the separate numerical Finish stepdown field has a predicate requiring Value. The native contour tests accept the mode override. This audit checked field wiring and source tests, without editing either control on a generated job. [Fields](../../../cam/workbench/src/ui/fields/Fields.tsx) · [Contour tests](../../../crates/chipwise-cam/src/engine/contour/tests.rs)

## Readback

Start the existing workbench binary from scratch state. In a shell where `CHIPWISE_CAM` is the absolute path to the binary, run the following and retain the process PID printed by the shell if running it in the background.

```sh
scratch=$(mktemp -d)
mkdir "$scratch/config" "$scratch/workspace"
FUSION_CAM_CONFIG_ROOT="$scratch/config" "$CHIPWISE_CAM" serve \
  --port 0 --workspace "$scratch/workspace" --event-log-dir off
```

In another shell, set `CHIPWISE_URL` to the loopback URL printed by the server and `CHIPWISE_CAM` to the same binary path. Run these commands from the matching repository checkout root. The snapshot above used an existing binary, timestamped about one minute after the source revision. The commit and binary hash record the observed checkout and executable, with no embedded build provenance checked.

```sh
scratch=$(mktemp -d)
curl -fsS "$CHIPWISE_URL/api/manifest" > "$scratch/manifest.json"
revision=$(git rev-parse HEAD)
binary_sha256=$(sha256sum "$CHIPWISE_CAM" | cut -d ' ' -f 1)
node docs/research/portfolio/inventory.mjs "$scratch/manifest.json" "$revision" "$binary_sha256" \
  > "$scratch/inventory.json"
node docs/research/portfolio/inventory.mjs "$scratch/manifest.json" "$revision" "$binary_sha256" --fields \
  > "$scratch/inventory-fields.tsv"
cmp docs/research/portfolio/inventory.json "$scratch/inventory.json"
cmp docs/research/portfolio/inventory-fields.tsv "$scratch/inventory-fields.tsv"
```

To reproduce the feature-proposal check, upload `holes.step` with multipart fields `file` and `autoToolpaths=true`. Once `GET /api/jobs/{jobId}` reports planning false, take its first setup ID and revision. Query `GET /api/jobs/{jobId}/features?setup={setup}&rev={rev}`, then send `POST /api/jobs/{jobId}/proposals` with JSON keys `setup`, `rev` and `feature` for each pick above. The audit used only the proposal response and did not submit its commands.
