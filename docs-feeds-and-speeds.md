# Feeds And Speeds

This repo now includes a local calculator at `mymill_feeds`.

The configuration model is YAML-first:

- `mymill_feeds/data/tools.yaml` is the primary tool database you will edit.
- `mymill_feeds/profiles/machines/mymill.yaml` defines your machine.
- `mymill_feeds/profiles/materials/*.yaml` hold stock/material defaults.
- `mymill_feeds/profiles/strategies/*.yaml` define operation-style defaults like adaptive roughing or slotting.
- `mymill_feeds/profiles/tool_families/*.yaml` define broad cutter-family defaults like flat, ball, bullnose, and single-flute end mills.

Use the bundled flake app:

```sh
nix run .#mymill-feeds -- list-profiles
```

Primary workflow: list the YAML tool catalog, inspect one tool definition, then recommend a cut by tool ID.

```sh
nix run .#mymill-feeds -- list-tools

nix run .#mymill-feeds -- show-tool --tool-id speed_tiger_1_4_3fl

nix run .#mymill-feeds -- recommend \
  --tool-id speed_tiger_1_4_3fl \
  --strategy adaptive_roughing \
  --material aluminum \
  --doc-mm 3.0 \
  --woc-mm 1.0
```

The default `mymill` machine comes from `mymill_feeds/profiles/machines/mymill.yaml`.

If you want to import limits from LinuxCNC for comparison or one-off runs, you can still use:

```sh
nix run .#mymill-feeds -- recommend \
  --machine-ini ./mymill.ini \
  --machine-calibration ./mymill_feeds/data/mymill_calibration.yaml \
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
nix run .#mymill-feeds -- list-profiles strategies
```

Current built-in strategies:

- `standard`
- `adaptive_roughing`
- `slotting`
- `profile_finishing`
- `pocket_finishing`

Use `list-profiles tool_families` to see the bundled cutter families:

```sh
nix run .#mymill-feeds -- list-profiles tool_families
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
