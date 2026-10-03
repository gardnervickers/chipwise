# Fusion CAM Tools

Feeds-and-speeds calculations, tool catalogs, and Fusion CAM add-ins, extracted from `mymill`. The existing `mymill_feeds` Python package and command names remain stable.

- `mymill_feeds/`: reusable engine, profile loaders, JSON/terminal interfaces, and catalog editor.
- `fusion_addins/MymillCuttingData/`: cutting-data palette for an open operation.
- `fusion_addins/MymillRecipeGenerator/`: recipe preview and explicit operation updates.
- `posts/linuxcnc/`: LinuxCNC Fusion post, installation notes, and known-issue review.
- `scripts/`: shared installation tooling.
- `docs/feeds/`: calculation contracts and research.
- `tests/`: engine, adapter, and UI tests with frozen offline fixtures.

Future CAM/tool-management utilities can add sibling Python packages and Fusion add-ins. Keep Fusion API calls in adapters and calculation logic independently testable.

## Development

```sh
nix develop -c python -m pytest -q
nix run .#mymill-feeds-agent -- list-profiles
# Alternatively: python -m pip install -e '.[test]'
```

## Local machine configuration

Machine-specific files remain in the mill repository. Set the external configuration root when using its machine, catalog, or LinuxCNC importer:

```sh
export FUSION_CAM_CONFIG_ROOT=/Users/gardnervickers/src/github.com/gardnervickers/mymill
nix run .#mymill-feeds-agent -- list-tools
```

That root owns `mymill_feeds/data/`, `mymill_feeds/profiles/`, `mymill.ini`, and `tool.tbl`. External profiles override built-ins by name. Without it, portable profiles remain available and the bundled catalog is empty; select `--machine pm728vt` or another profile explicitly. No sibling checkout is guessed. The catalog editor writes to the selected configuration root. Test fixtures preserve a frozen migration baseline and never read live controller files.

## Fusion installation

From this checkout:

```sh
python3 scripts/install_fusion_addins.py --config-root /Users/gardnervickers/src/github.com/gardnervickers/mymill
```

The installer pins a Nix Python runtime, records the external configuration path in ignored `runtime.json` files, preserves previous installations as dated backups, and links both add-ins to this checkout. Reload/restart the add-ins in Fusion to replace previously loaded code. The older `fusion_addins/MymillCuttingData/install.py` command forwards to this installer and accepts the same arguments.

See [calculator documentation](docs-feeds-and-speeds.md), [cutting-data panel](fusion_addins/MymillCuttingData/README.md), and [migration provenance](docs/migration.md). The shared roadmap remains at Page `page_587b8813b5088191a87e5ec9745df90e`.
