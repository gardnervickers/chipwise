> Run these commands from this Chipwise checkout. Set `FUSION_CAM_CONFIG_ROOT` to the mill configuration checkout; machine/catalog paths below are relative to that checkout, not this utility repository. See README.md.

# Feeds And Speeds

This repo now includes a local calculator at `mymill_feeds`.

The configuration model is YAML-first:

- `mymill_feeds/data/tools.yaml` is the primary tool database you will edit.
- `mymill_feeds/profiles/machines/*.yaml` define machines (`pm728vt` and `tormach_770` are bundled; your own live in the configuration root).
- `mymill_feeds/profiles/materials/*.yaml` hold stock/material defaults.
- `mymill_feeds/profiles/strategies/*.yaml` define operation-style defaults like adaptive roughing or slotting.
- `mymill_feeds/profiles/tool_families/*.yaml` define broad cutter-family defaults like flat, ball, bullnose, and single-flute end mills.

Use the bundled flake app:

```sh
nix run .#chipwise -- list-profiles
```

For automation or LLM-driven workflows, there is also a machine-oriented CLI that always returns JSON:

```sh
nix run .#chipwise-agent -- list-tools
```

Primary workflow: list the YAML tool catalog, inspect one tool definition, then recommend a cut by tool ID.

```sh
nix run .#chipwise -- list-tools

nix run .#chipwise -- show-tool --tool-id speed_tiger_1_4_3fl

nix run .#chipwise -- recommend \
  --tool-id speed_tiger_1_4_3fl \
  --strategy adaptive_roughing \
  --material aluminum \
  --doc-mm 3.0 \
  --woc-mm 1.0
```

The default `mymill` machine comes from the configuration root's `mymill_feeds/profiles/machines/mymill.yaml`; without a configuration root, select `--machine pm728vt` or another bundled profile.

If you want to import limits from LinuxCNC for comparison or one-off runs, you can still use:

```sh
nix run .#chipwise -- recommend \
  --machine-ini "$FUSION_CAM_CONFIG_ROOT/mymill.ini" \
  --machine-calibration "$FUSION_CAM_CONFIG_ROOT/mymill_feeds/data/mymill_calibration.yaml" \
  --tool-id speed_tiger_1_4_3fl \
  --material aluminum \
  --doc-mm 3.0 \
  --woc-mm 1.0
```

Tool definitions come from:

- `mymill_feeds/data/tools.yaml` as the primary catalog of cutters, geometry, tool numbers, and material overrides
- `tool.tbl` only as an optional fallback lookup path when you want to resolve by tool number outside the YAML catalog
- `mymill_feeds/data/tool_table_tools.yaml` only for legacy `tool.tbl` fallback metadata

`list-tools` shows the YAML tool IDs you can pass to `show-tool` and `recommend`.

Use `list-profiles strategies` to see the bundled strategy options:

```sh
nix run .#chipwise -- list-profiles strategies
```

Current built-in strategies:

- `standard`
- `adaptive_roughing`
- `slotting`
- `profile_finishing`
- `pocket_finishing`
- `facing`

Roughing strategies (`standard`, `adaptive_roughing`, `slotting`, `facing`) are limited by bending stress and hold deflection to four times the tool's `max_deflection_mm` (their `deflection_scale`), warning above twice it; finishing strategies use the tool limit. See [load model](docs/feeds/load-model.md).

Use `list-profiles tool_families` to see the bundled cutter families:

```sh
nix run .#chipwise -- list-profiles tool_families
```

Constraint precedence now works like this:

1. generic material defaults
2. tool-family material adjustments
3. tool-specific material adjustments
4. tool-specific exact material overrides
5. strategy scaling
6. explicit CLI overrides

That means most new tools should only need geometry, family, and basic metadata in `tools.yaml`. Exact `material_overrides` are now for cutters you have manufacturer data or proven machine-specific numbers for.

If you want to keep using tool numbers, `show-tool --tool-number ...` and `recommend --tool-number ...` first look for a matching `tool_number` in `mymill_feeds/data/tools.yaml`, then fall back to `tool.tbl` plus `mymill_feeds/data/tool_table_tools.yaml`.

The named `--tool` profile path still exists as a fallback, but the intended v2 path is `--tool-id`.

## Agent CLI

`chipwise-agent` (alias `mymill-feeds-agent`) keeps the same core operations as the human CLI, but always emits stable JSON with a top-level `ok` flag and exits non-zero on errors.

Examples:

```sh
nix run .#chipwise-agent -- list-profiles

nix run .#chipwise-agent -- show-tool --tool-id speed_tiger_1_4_3fl

nix run .#chipwise-agent -- recommend \
  --tool-id speed_tiger_1_4_3fl \
  --material aluminum \
  --strategy adaptive_roughing \
  --doc-mm 2.0 \
  --woc-mm 1.0
```

`recommend` also accepts a single JSON request object from a file or stdin, which is usually easier for agents to construct:

```sh
cat <<'JSON' | nix run .#chipwise-agent -- recommend --input -
{
  "tool_id": "speed_tiger_1_4_3fl",
  "material": "aluminum",
  "strategy": "adaptive_roughing",
  "doc_mm": 2.0,
  "woc_mm": 1.0
}
JSON
```

CLI flags override the JSON payload when both are present.

There is also a repo-local Codex/OpenAI skill at `.codex/skills/mymill-feeds-agent`. Invoke it explicitly as `$mymill-feeds-agent` when you want an agent to use this calculator through the machine-readable CLI rather than the TUI.

## Hole making and new constraints

```sh
nix run .#chipwise-agent -- tap --machine pm728vt --material aluminum --diameter-mm 6 --pitch-mm 1
nix run .#chipwise-agent -- ream --machine pm728vt --material aluminum --diameter-mm 6 --pilot-diameter-mm 5.7
nix run .#chipwise-agent -- thread-mill --machine pm728vt --material aluminum \
  --tool-diameter-mm 4.5 --tool-flutes 3 --tool-stickout-mm 15 --major-diameter-mm 8 --pitch-mm 1.25
```

`recommend` also accepts `--max-cusp-height-mm`, `--min-relative-tool-life` and, for a twist drill opening a pilot hole, `--pilot-diameter-mm`. Drill recommendations use feed per revolution from the drill feed table, the drilling speed table and deep-hole derating; results report thrust, and a drill short of spindle torque is told which pilot or steps would fit. See [hole making](docs/feeds/holemaking.md) and [load model](docs/feeds/load-model.md).

Bundled materials now include `steel_1018`, `steel_4140`, `titanium` and `aluminum_cast_high_silicon` (carbide only), sourced from the RedLine end mill charts.

## Fusion Tool Library Recipes

`chipwise-recipes` (alias `mymill-fusion-recipes`) reads exported CAM tool-library JSON, extracts tool geometry, runs the same `mymill_feeds` calculator for selected materials and strategies, and writes auditable recipe JSON. It does not mutate Fusion libraries directly.

```sh
nix run .#chipwise-recipes -- \
  --input fusion-tools.json \
  --output fusion-recipes.json \
  --material aluminum \
  --strategy adaptive_roughing \
  --strategy profile_finishing
```

It is also pipe-friendly:

```sh
cat fusion-tools.json | nix run .#chipwise-recipes -- --input - --output -
```

The output includes one `fusion_preset` object per valid tool/material/strategy combination with spindle speed, cutting feed, plunge feed, DOC, WOC, chipload, MRR, power, and limiting constraints. Incomplete tools are listed under `skipped_tools` with a reason so a bad library entry does not fail the whole batch.

The importer is intentionally tolerant of Fusion-style JSON fields such as `data[]`, `geometry.DC`, `geometry.LCF`, `geometry.NOF`, `geometry.LB`, `post-process.number`, `description`, `type`, `unit`, and `BMC` (cutter material), with `GRADE` as a fallback. `SIG` is a drill-point angle and is never imported as helix angle. An explicit zero helix is preserved; a missing helix defaults to 30 degrees with a warning. Missing tool material defaults to carbide unless overridden with `--default-tool-material hss`.


## Operation cutting-data add-in direction

The existing `fusion_addins/MymillRecipeGenerator` is a generic recipe preview
prototype. The intended replacement calculates cutting data for one operation,
using its current engagement settings rather than choosing a generic
geometry envelope from cutter diameter.

The intended interaction is a compact persistent Fusion palette with the target
operation, machine, material, an aggressiveness control, Calculate, and Apply.
The aggressiveness control should choose within the tool/material chipload
range and re-evaluate machine power, torque, feed and cutter-deflection limits;
it must not simply multiply the final feed or relax machine limits. Initially,
stepdown and stepover stay fixed at the operation's values. If those values do
not admit a valid cut, show the limiting constraint instead of silently changing
them. A later explicit option can recommend different engagement settings.

Read the setup's Fusion machine and associate it with a calculator profile.
Use exposed Fusion limits together with the profile's calibrated power/torque
model and derating, taking the stricter limit where both describe the same
quantity. If there is no known profile, require an explicit machine choice and
remember it for the setup. The profile is an estimate of machine capability,
not a prediction of chatter or workholding stiffness.

The adapter must read evaluated CAM parameter values with correct API units,
not parse numeric prefixes of expressions. For example, the current Fusion
adapter document reports a 6.35 mm cutter as `tool_diameter.value.value = 0.635`
and an 18 mm flute length as `1.8` (length values are in centimeters). Resolve
actual below-holder reach separately from body length, axial stepdown and total
feature depth. Surface-relative height offsets alone are not the feature depth.

Start with a single saved 2D adaptive operation and verified tool geometry.
Calculate from its actual optimal load and enabled stepdown, preview current
and proposed cutting data, and apply only the fields shown in the preview.
Invalidate the preview if its input snapshot changes before Apply. Unsupported
strategies should be identified explicitly; bores need engagement and internal
circular-feed handling, and face mills need appropriate insert geometry/modeling
before they are added.

A persistent palette is supported while Fusion commands are open:
https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/Palettes_UM.htm
The API exposes setup machines and stored operation parameters:
https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/cam_Setup_machine.htm
https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/CAMParameters_UM.htm

Live access/UI experiment (2026-10-02) on the ER-M100 CAM document verified
that a palette can read the operation's unsaved native-editor values. A spindle
edit from 2000 to 2123 rpm was visible through `Operation.parameters` before
OK. Adaptive optimal load changed from 1.302 to 1.111 mm and maximum stepdown
from 3 to 2.222 mm were also visible before OK, in API centimeters.

A palette HTML event wrote `tool_feedCutting.expression = "1037 mm/min"`
while the native editor remained open. The visible cutting-feed field updated
immediately, including in a second test with the Tool tab already displayed.
Cancel restored the original RPM, feed, stepdown and optimal load. The linked
lead-in, lead-out and transition feeds followed cutting feed automatically;
the eventual Apply preview must show dependent changes and preserve formulas.
All temporary panel/event handlers were removed after verification.

Right-side palette docking was tested: the native CAM editor appears beside
the docked panel. This provides a supported UI route for Calculate, the
aggressiveness control, and Apply without a close/reopen cycle. Capture the
operation from `activeSelections` before the native edit command starts, since
selection becomes empty while editing. Treat the target as document-scoped and
clear it when the editor ends or the document changes.

The native `IronEditOperation` application starting/created events were
observable, but attaching a `CommandDefinition.commandCreated` handler did not
produce a native Command object. Adding a button inside the native editor is
therefore not established; use the adjacent palette. New-operation creation,
unsaved tool changes, full machine capability extraction, and calculator
latency remain to be tested. The working access prototype did not calculate
feeds or install a production add-in.

Keep the calculator separate from the Fusion UI. It can run in the repo's Nix
Python environment through a worker process, using a structured JSON request
and response; Fusion API reads and writes stay on Fusion's main thread. This
avoids a network service and avoids loading the calculator's YAML dependency
into Fusion's embedded Python. Installation, calculation latency, and the remaining editor cases still
need live Fusion testing before calling the replacement usable.
