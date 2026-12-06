# Chipwise

Machine-aware feeds and speeds for Fusion CAM, backed by a native Rust calculator. The Fusion add-ins read the operation's tool and engagement limits, calculate cutting data, and apply isolated operation overrides. Python keeps profile/catalog loading, orchestration and the compatible public APIs; configured Fusion calculations use the Rust backend.

- `crates/chipwise-feeds/`: pure Rust calculations and the `chipwise-feeds-native` JSONL executable.
- `mymill_feeds/`: profiles, catalog tools, calculator adapters and command-line interfaces.
- `fusion_addins/MymillCuttingData/`: cutting-data palette for an open operation.
- `fusion_addins/MymillRecipeGenerator/`: recipe preview and explicit operation updates.
- `docs/feeds/` and `tests/`: calculation contracts and source/headless validation with frozen offline fixtures.

- `cam/`: the native STEP-to-CAM app's web workbench, samples, tools and dependency pins.
- `crates/chipwise-cam/`, `crates/chipwise-post/`, and `crates/chipwise-cam-server/`: STEP job authoring, canonical toolpaths and TCP posting, and the local server and CLI.

The active project includes feeds and speeds, the Fusion add-ins and native STEP-to-CAM under `cam/`. The earlier browser/WASM CAM and GPU prototypes are preserved in Git history.

## Local STEP CAM

Build with the project Nix shell, which supplies Rust 1.98.1 and Python. On a system without Nix, use Python 3.12+, Rust 1.98.1 or newer, Git, and a system linker. The dependency bootstrap verifies and patches the pinned STEP import dependencies. The workbench and its three.js dependency are embedded in the binary.

```sh
nix develop -c python cam/scripts/fetch_camlib.py
nix develop -c cargo build --release -p chipwise-cam-server
target/release/chipwise-cam serve --host 127.0.0.1 --port 8737 --workspace ./jobs
```

Open `http://127.0.0.1:8737`, or add `--open` on a desktop. Upload a STEP to inspect the part, define stock and fixtures, edit the operation list and review calculated cutting data or the setup sheet. The CLI accepts the saved workbench job payload as well as standalone native job JSON. `chipwise-cam post` replays each setup program and makes the same release decision as the workbench: a finding that blocks export there, including an unaccepted reviewable one, stops the CLI with the same reasons.

```sh
target/release/chipwise-cam plan cam/samples/bracket.step --out bracket-plan.json
```

The default job uses 6061 aluminum and the generic LinuxCNC mill profile. Pass `--job FILE` to use a saved job JSON file. The legacy planning engine was removed on 2026-11-30. The strategy registry plans facing (WP-20); other operation kinds report that no strategy is available yet, pending 2D profiling (WP-21), 3D adaptive clearing (WP-25) and the rest of the plan. A job whose enabled operations have no strategy shows the empty program state, and Post refuses to write a file. The pinned legacy engine is port source only. Fetch it with `nix develop -c python cam/scripts/fetch_camlib.py --port-source` for strategy ports or the standalone S2 spike. See the [API and job model](cam/API.md) and the [postprocessor extension guide](crates/chipwise-post/README.md).

The pinned `specify-core` runs in process with its CLI disabled. Its upstream geometry kernel scales lengths to millimetres. The carried unit qualification patches require explicit supported, uniform STEP units before geometry import so omitted or conflicting units cannot silently be interpreted as millimetres.

Circle-segment finishing uses the native [cutter profiles](crates/chipwise-cutter/README.md),
[curvature-matched axis policy](crates/chipwise-camcore/README.md) and optional
[contact-diameter feeds](crates/chipwise-camcore/FEEDS.md#use-the-actual-contact-diameter).

The workbench records plan outcomes, polling stalls, playback seeks and export activity in versioned JSON Lines. With `--workspace ./jobs`, each job writes to `./jobs/<job-id>/events.jsonl`. Set `--event-log-dir DIR` or `CHIPWISE_CAM_EVENT_LOG_DIR` to choose another root. Use `off` to disable logging. [Event schema and limits](cam/API.md#diagnostic-event-log)

## Development

Use the project Nix shell. Standalone Cargo commands in a fresh checkout require the native CAM source bootstrap.

```sh
nix develop -c scripts/check.sh
# Focused checks:
nix develop -c python cam/scripts/fetch_camlib.py
nix develop -c cargo build --locked --release -p chipwise-feeds --bin chipwise-feeds-native
nix develop -c python -m pytest -q
nix develop -c node --test tests/dashboard_*.test.cjs
nix run .#chipwise-agent -- list-profiles
```

The full check command prepares the pinned CAM dependencies, builds the native calculator, runs Rust, Python/Fusion and embedded palette tests, checks the frozen feeds fixtures, and builds/verifies the Python distribution inputs. The reviewer runs it once on a frozen candidate; workers use focused checks. The Fusion palette's HTML/JavaScript stays part of the add-in.

Source/headless checks do not establish live Fusion Apply/Cancel behavior, toolpath acceptance or physical machining validation.

## Local machine configuration

Machine-specific files remain in an external configuration checkout:

```sh
export FUSION_CAM_CONFIG_ROOT=/Users/gardnervickers/src/github.com/gardnervickers/mymill
nix run .#chipwise-agent -- list-tools
```

That root owns machine profiles, calibration, live tool catalogs, `mymill.ini` and `tool.tbl`. External profiles override built-ins by name. Keep only intended overrides there; a copied built-in profile hides later built-in corrections. Without a configured root, portable profiles remain available and the bundled tool catalog is empty. No sibling checkout is guessed. The catalog editor writes only to the selected configuration root. Frozen test fixtures never read live controller files.

## Fusion installation

From a source checkout, when you intend to update the local Fusion installation:

```sh
nix develop -c python scripts/install_fusion_addins.py --config-root /Users/gardnervickers/src/github.com/gardnervickers/mymill
```

The installer builds/probes `chipwise-feeds-native`, pins a Nix Python runtime, and records native executable identity and the external configuration path in ignored `runtime.json` files. `--native /absolute/path/to/chipwise-feeds-native` selects an already built executable. A missing, stale or incompatible configured native backend fails the calculation visibly.

Add each `fusion_addins/<name>` folder once with the + button in Utilities > Add-Ins. Reload/restart the add-ins after updating loaded add-in code. The older `fusion_addins/MymillCuttingData/install.py` command forwards to the shared installer. Installation changes runtime configuration; ordinary source checks do not run it.

The source distribution includes the Rust workspace and native build inputs. A Python wheel contains Python modules and add-in assets; it does not bundle the native executable or configure Fusion. Use a source checkout/source distribution for the supported native build and installation workflow.

See [calculator documentation](docs-feeds-and-speeds.md), [cutting-data panel](fusion_addins/MymillCuttingData/README.md), and [migration provenance](docs/migration.md).

## Compatibility

The public commands remain `chipwise`, `chipwise-agent`, `chipwise-recipes` and `chipwise-tui`, with the original `mymill-*` aliases. Python `mymill_feeds` imports, Fusion add-in identifiers and saved tool metadata remain compatible. Select local machine and tool configuration with `FUSION_CAM_CONFIG_ROOT`.

## Preserved work

The main history contains two WIP source checkpoints before this refocus:

- `c6e716a7797ca0492515eae94162be40bd3d4281`: the original local browser/GPU source, current Fusion policy work, example geometry and unique source variants from twelve managed worker checkouts.
- `4747d6ae66e814db878e84228a884b66c40d8fd6`: the coherent later browser source, merged with published main `8b517f052b5b1188afd4f25f822bb5493ed3486c`. Its `archive/checkpoint-inventory.json` records source hashes, executable flags and reconstruction references for the worker variants.

These are preservation checkpoints with full-suite validation pending at capture. Generated bundles, downloaded vendor dependencies, credentials, runtime configuration and native caches are excluded. The active scope commit follows these checkpoints on `main`.
