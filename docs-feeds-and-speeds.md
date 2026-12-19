> Run these commands from this Chipwise checkout. Set `FUSION_CAM_CONFIG_ROOT` to the mill configuration checkout; machine/catalog paths below are relative to that checkout, not this utility repository. See README.md.

The Python package and its Nix apps contain the calculator adapters. The source
distribution includes the native calculator and its math dependency. Run
`nix run .#chipwise-agent -- list-profiles` from the extracted source to build
the matching calculator. A wheel needs `FUSION_CAM_FEEDS_NATIVE` pointing at a
matching executable. Use the repository for the STEP workbench and CAM library.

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

`chipwise-agent` keeps the same core operations as the human CLI, but always emits stable JSON with a top-level `ok` flag and exits non-zero on errors.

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

`chipwise-recipes` reads exported CAM tool-library JSON, extracts tool geometry, runs the same `mymill_feeds` calculator for selected materials and strategies, and writes auditable recipe JSON. It does not mutate Fusion libraries directly.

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