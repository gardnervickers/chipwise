# Chipwise

Machine-aware feeds-and-speeds calculations and Fusion CAM add-ins. Calculate from the operation’s tool and engagement limits, tune intensity, and apply isolated operation overrides. Extracted from `mymill`; the existing Python imports, commands, and Fusion add-in IDs remain compatible.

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
nix develop -c node --test tests/dashboard_*.test.cjs
nix run .#chipwise-agent -- list-profiles
# Alternatively: python -m pip install -e '.[test]'
```

## Local machine configuration

Machine-specific files remain in the mill repository. Set the external configuration root when using its machine, catalog, or LinuxCNC importer:

```sh
export FUSION_CAM_CONFIG_ROOT=/Users/gardnervickers/src/github.com/gardnervickers/mymill
nix run .#chipwise-agent -- list-tools
```

That root owns `mymill_feeds/data/`, `mymill_feeds/profiles/`, `mymill.ini`, and `tool.tbl`. External profiles override built-ins by name, so keep only profiles you mean to change there: the machine profile, and any material, strategy or tool family you have tuned. A copy of a built-in profile hides later corrections to it, so calculations warn when an external material, strategy or tool family differs from the built-in of the same name, and name the file. Without the root, portable profiles remain available and the bundled catalog is empty; select `--machine pm728vt` or another profile explicitly. No sibling checkout is guessed. The catalog editor lists built-in and external profiles together and writes to the selected configuration root: saving a built-in creates an override there, and deleting the override goes back to the built-in. Test fixtures preserve a frozen migration baseline and never read live controller files.

## Fusion installation

From this checkout:

```sh
python3 scripts/install_fusion_addins.py --config-root /Users/gardnervickers/src/github.com/gardnervickers/mymill
```

The installer pins a Nix Python runtime, records the external configuration path in ignored `runtime.json` files, and removes symlinks that older versions placed in Fusion's AddIns folder. Fusion lists a symlinked add-in twice, so add each `fusion_addins/<name>` folder once with the + button in Utilities > Add-Ins instead. Reload/restart the add-ins in Fusion to replace previously loaded add-in code; the Chipwise palette's calculator process restarts by itself when `mymill_feeds` changes. The older `fusion_addins/MymillCuttingData/install.py` command forwards to this installer and accepts the same arguments.

See [calculator documentation](docs-feeds-and-speeds.md), [cutting-data panel](fusion_addins/MymillCuttingData/README.md), and [migration provenance](docs/migration.md). The shared roadmap remains at Page `page_587b8813b5088191a87e5ec9745df90e`.


## Compatibility

The public commands are `chipwise`, `chipwise-agent`, `chipwise-recipes`, and
`chipwise-tui`. The original `mymill-*` command names remain aliases.
`mymill_feeds` imports and the existing Fusion add-in identifiers remain stable,
so installations and saved tool metadata continue to work. Local machine and tool
configuration is selected explicitly with `FUSION_CAM_CONFIG_ROOT`.
