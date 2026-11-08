# Chipwise

Browser CAM adapted from [step2cam](https://github.com/pzfreo/step2cam), with STEP
feature recognition through specify-core/quiddity, a Rust planner and feeds
engine, and LinuxCNC output through pinned stevecad/camlib. The browser project
model keeps detected geometry, user corrections, and strategy choices separate.

The Rust/browser path is under active development. The existing Python feeds
utilities and Fusion add-ins remain intact; wiring Fusion to Rust is deferred.
See [browser CAM foundation](docs/browser-cam.md) and the exact
[upstream pins](upstream-sources.json).

## Browser development

```sh
nix develop -c scripts/build-web.sh
nix develop -c python scripts/serve-web.py
# Open http://127.0.0.1:8790
```

Use `scripts/build-web.sh --ui-only` for the fixture UI preview without compute
artifacts, or `--reference` for the preserved upstream browser example. A UI-only
preview does not validate STEP import or generated toolpaths. The local server
sends COOP/COEP headers for browser compute. Dependency fetching requires the
provisioned `robo-gh` helper and preserves unexpected local vendor changes.

- `apps/web/`: Chipwise browser UI.
- `packages/`: project state and bounded browser compute workers.
- `rust/`: adapted step2cam planner, jobs, and LinuxCNC post.
- `crates/`: pure Rust project model and feeds engine.
- `demo/`, `references/step2cam/`: preserved upstream references.

The reviewer runs `nix develop -c scripts/check.sh` once on a frozen candidate;
`--legacy` also checks the existing Python/Fusion baseline. Workers run focused
package tests. Full browser build and browser smoke checks remain separate.

## Existing Python and Fusion utilities

Machine-aware feeds-and-speeds calculations and Fusion CAM add-ins. Calculate
from operation tool and engagement limits, tune intensity, and apply isolated
operation overrides. Extracted from `mymill`.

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
