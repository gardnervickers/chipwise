# Chipwise tools API

The `chipwise-tools` crate exposes native library serde types and format adapters for CAM server integration. The CLI serializes the same types. The [schema reference](SCHEMA.md) and [JSON Schema](tool.schema.json) describe native library JSON.

## CLI contract

Every command writes one JSON object to stdout with `ok` (boolean), `command` (string), and `schema_version` (currently `1`). Success exits 0. Argument, I/O, and parse errors exit 1 with `error: {"message": "..."}`. Reports with error-severity issues exit 1 and include their issues. Warning-only reports exit 0.

| Command | Additional response fields |
| --- | --- |
| `import --from fusion\|linuxcnc\|chipwise\|default FILE [--out PATH]` | `library`, `issues`, `out` (written path or null) |
| `export --to fusion\|linuxcnc\|chipwise LIB.json [--out PATH]` | `format`, `data`, `out` (written path or null) |
| `validate LIB.json [--machine NAME_OR_PATH]` | `issues` |
| `query LIB.json --feature JSON [--machine NAME_OR_PATH]` | `candidates`, `rejections`. An invalid machine profile also reports `issues` and exits 1. |
| `machines [--dir DIRECTORY]` | `machines` (array sorted by profile name), `issues` |
| `machine show NAME_OR_PATH` | `machine`, `issues` |

Import writes native library JSON to `--out` after successful conversion. External-format adapters report source conversion issues. Run `validate` for semantic checks on converted tools. Native import runs those checks directly. Export returns a JSON object as `data` for Fusion and native formats, or the table text as a JSON string for LinuxCNC. `--out` receives the actual requested file format. Query rejections are successful results even when every tool is rejected.

Machine names resolve against `mymill_feeds/profiles/machines` under the current directory. A YAML file can also be passed directly. `machines --dir` lists the profiles in a different directory.

```sh
chipwise-tools import --from fusion fusion-library.json --out shop.json
chipwise-tools validate shop.json --machine generic-mill
chipwise-tools query shop.json --machine generic-mill \
  --feature '{"kind":"pocket","min_corner_radius":3,"depth":18,"floor_width":20}'
chipwise-tools export --to linuxcnc shop.json --out tool.tbl
chipwise-tools machine show bt30-carousel-vmc
```

## Rust entry points

All functions and model types are exported at the crate root. `Result<T>` contains `chipwise_tools::Error` for file, JSON, YAML, or input failures.

| Function | Return value and behavior |
| --- | --- |
| `import_fusion(input, source_file)`, `import_linuxcnc(input, source_file)`, `import_default(input, source_file)` | `Result<ImportReport>` with converted `library` and conversion `issues`. Input is text and source file is an optional label. |
| `import_linuxcnc_with_metadata(table, metadata_yaml, source_file)` | Same result with a supplementary, T-number-indexed mill tool YAML overlay. |
| `import_chipwise(input)` | `Result<ImportReport>` with the parsed native library and semantic issues. |
| `export_fusion(&library)`, `export_chipwise(&library)` | `Result<serde_json::Value>`. |
| `export_linuxcnc(&library)` | `Result<String>` with metric tool table text. |
| `validate(&library)`, `validate_machine(&machine)` | `Vec<Issue>`. |
| `candidates(&library, &query, machine.as_ref())` | `QueryReport` with ranked candidates and per-tool rejections. Call `FeatureQuery::validate()` to report malformed query parameters before selection. |
| `Machine::from_yaml(yaml)`, `load_machine(path)`, `find_machine(name_or_path, dir)`, `load_machines(dir)`, `bundled_machines()` | Parsed profile or list. Bundled profiles are available without the source tree. Run `validate_machine` for numeric and semantic checks. |
| `tool_fits_machine(&tool, &machine)` | `Vec<Issue>`, resolving an inline holder when present. |
| `tool_fits_machine_with_holder(&tool, library.holder_for(&tool), &machine)` | The same checks with a holder resolved from the library. |
| `Tool::effective_cutting_length()` | The smaller of flute length and stickout, when both are known. |
| `Tool::max_cutting_diameter()` | Largest cutting diameter. For a tapered end mill, this is computed from the tip, taper and axial flute length. |
| `Tool::max_reachable_depth(holder, opening_width)` | Stickout plus the portion of the modeled holder envelope that fits a centered opening. Without a known opening or envelope, the holder stays above the opening. |
| `Tool::assembly_gauge_length(holder)`, `Holder::envelope()` | Optional assembly gauge length and ordered `(z, radius)` pairs, respectively. |

Issues contain `severity` (`error` or `warning`), `tool_id` (string or null for library, holder, and machine issues), `field`, `message`, and `fix_hint`.

## Format mappings

**Fusion.** Imports `data` in tool-array order and maps `DC`, `LCF`, `OAL`, `SFDM`, `RE`, `NOF`, and thread fields to native geometry. It converts inch dimensions and holder segments to millimeters, including holders with their own unit. `SIG` is the drill or spot point angle. For a chamfer-family tool, an explicit included angle takes precedence and `TA` supplies the half-angle when present. The full included angle is twice the taper angle. [Autodesk tool reference](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID-A0197982-0082-45AF-B848-8D62CAF57C49.htm)

Fusion's bundled `tapered mill` records use `tapered-type`. For `tapered_bull_nose` with `RE = 0`, `DC` is the flat tip diameter. For `tapered_ball`, `RE` is the nose radius and `DC = 2 × RE × cos(TA) / (1 + sin(TA))`, the diameter where the tangent cone would meet the tool tip plane. Import computes the native flute-end `diameter` from the tip, `TA` and `LCF`. For a sparse record with only `DC` and `TA`, import recovers the tip from `DC` using the subtype and reports a warning. With no subtype or radius supplied, it assumes a flat tip. Export writes Fusion's `DC`, `RE` and subtype. Fusion's legacy `tip-diameter` is the flat land diameter (`DC − 2 × RE`) and is omitted in its bundled tapered records.

Stickout comes from the explicit below-holder length, then the difference between the assembly and holder gauges, then `LB` as an estimated body-length proxy. Identical embedded holder definitions share a library entry. Unsupported cutters import as `other` with the original type and a warning. Export re-embeds referenced holders. It preserves the tool's Fusion source units when available so `start-values` presets retain their meaning. Additional modeled fields such as coolant, ranged pitch and arbitrary overrides can use a `chipwise` extension. Standalone holders and unmodeled Fusion metadata are outside the exchange.

**LinuxCNC.** Imports metric `T`, `P`, `D`, and `Z` table fields. The comment supplies the name and may identify the cutter family, flute count, or an inch fraction marked `LOC` for length of cut. Unknown families produce a warning. When `D` is missing or zero, a recognized end mill with an unambiguous fractional inch diameter in its comment can supply that dimension, with a warning. The table has no stickout or point angle fields. Missing point angles are validation warnings. A positive Z offset is a gauge-length proxy, with a warning to verify the controller datum. Zero and negative offsets leave the gauge length unknown. The companion YAML can supply known cutter geometry such as stickout, flute length, and point angle. Its supplied flute length takes precedence over a comment. Export requires unique T numbers, sets `P` from `T`, and writes the name as the comment. It emits `D` and `Z` when diameter and gauge length are available. Axis offsets and tool table calibration metadata beyond these fields are outside the exchange.

**Default.** Reads the CAM default library's flat tool records, including `type`, geometry, and optional tool numbers. Accepts nested geometry and common metric aliases. The paired `holder_diameter` and `holder_length` fields supply shared cylindrical holders. Pitch ranges, cutter-specific overrides, and explicit cutter dimensions are preserved. Global CAM settings such as `clearance_mm` are consumed by the planner outside this tool library.

Default records and LinuxCNC YAML overlays accept `tip_diameter` or `tip_diameter_mm`, and `taper_angle` or `taper_angle_deg`. For a tapered end mill, LinuxCNC's `D` field is the flute-end diameter. If `D` is omitted, the supplied tip, taper and flute length define the diameter.

## Feature queries

Feature JSON has a `kind` tag and the fields below. Lengths are in millimeters, angles in degrees, and area in square millimeters. All dimensions and optional `min_rpm` are positive. `reach_margin` defaults to 0.25 mm for features with cutting depth and may be set to zero.

| Kind | Required fields | Compatibility rule |
| --- | --- | --- |
| `hole` | `diameter`, `depth`, `through` (boolean), optional `thread: {"size":"M6","pitch":1}` | Plain holes match drill diameter within 0.05 mm. Plain blind depth is measured to the point. Plain through depth measures the full-diameter wall and adds the drill point projection when the angle is known. Otherwise, the required depth is a lower bound and reach is unverified. A threaded hole uses nominal finished diameter. Taps match that diameter, size and pitch. Thread mills need a suitable cutter diameter, size or supported pitch range, and body clearance. Fixed pitch tolerance is 0.01 mm. |
| `pocket` | `min_corner_radius`, `depth`, `floor_width` | Cutter fits within twice the corner radius and the floor width. Reach accounts for cutter body and holder clearance in a centered opening. |
| `slot` | `width`, `depth` | Cutter and assembly fit the modeled slot opening. |
| `shoulder` | `depth`, `wall_height` | Exposed cutting edge covers the wall height. Reach covers the larger of depth and wall height. |
| `chamfer` | `width`, `angle` | Radial width and included angle fit the cutter's conical cutting band. Angle tolerance is 1 degree. |
| `freeform` | `min_concave_radius`, `depth` | Ball or bullnose radius fits the concavity and the exposed tool can reach its depth. |
| `face` | `area` | Face mill or suitable end mill, with optional machine and RPM constraints. Area alone supplies no width or depth. |

Pocket and slot depth may be cut in axial steps when the cutter body clears the modeled opening. Holder entry uses 0.1 mm diametral clearance. Reach checks for other feature kinds keep the holder above the work. Holder and cutter-body checks use the supplied opening width. Actual clearance along a toolpath depends on local geometry, cutter offset, fixturing, and the selected path. Thread milling also requires verifying the pilot opening and thread form. Thread lead and blind-hole bottom allowances depend on the cutter and operation.

A candidate contains `tool_id`, `score`, `reasons` (plain-English strings), and `limits` (`diameter`, `stickout`, `stickout_is_estimate`, `required_depth`, `max_reachable_depth`, `effective_cutting_length`, `reach_warning`, `min_rpm`, `max_rpm`). Unknown limits are null. A non-null `reach_warning` describes which installed dimensions to verify before cutting. Known length shortfalls still cause rejection. For features that keep the holder above the work, the overall cutter length bounds the possible reach. Ranking uses the logarithm of a stiffness proxy, `diameter⁴ / stickout³`, descending, with tool ID breaking ties. For unknown stickout, scoring uses the larger of required depth and diameter as its length. Unverified reach subtracts 3 from the score. A rejection contains `tool_id` and `reasons`. Candidate selection provides a geometry and RPM screen. Feeds, toolpath collision checks, and machining acceptance remain downstream.

For tapered end mills, opening fit, candidate diameter and ranking use the computed flute-end diameter. Freeform fit uses the tapered ball's nose radius.

## Machine profiles

Profiles retain feeds keys `name`, `description`, `min_rpm`, `max_rpm`, `peak_torque_rpm`, `max_feed_mm_min`, `spindle_power_kw`, `power_scale`, `torque_scale`, `surface_speed_scale`, and `chipload_scale`. Optional CAM keys are `travel: {x, y, z}` in mm, `max_rapid_mm_min`, `tool_changer: {kind, capacity, tool_change_time_s}`, `spindle_taper`, `max_tool_length`, `max_tool_diameter`, `coolant`, `controller`, `default_post`, and `work_offsets` (an array of strings such as `G54`). Changer kinds are `manual`, `carousel`, `umbrella`, `atc_arm`, and `rack`.

The existing feeds loaders accept these extra fields in the same YAML file. Machine fit uses holder taper when known, assembly gauge length and maximum tool or holder diameter, and the overlap of machine and tool spindle speeds. An explicit query `min_rpm` further constrains that overlap. Measured stickout also bounds the installed length from below. Unknown assembly dimensions and taper can produce warnings.
