# Chipwise

Chipwise is a Rust CAM kernel for three-, four- and five-axis machines. The local STEP workbench and embedded clients share planning, stock, verification and posting. See the [kernel map](docs/kernel.md), [public library](crates/chipwise/src/lib.rs) and [standalone calculator](docs-feeds-and-speeds.md).

[Engineering handoff and independent projects](docs/handoff.md) · [Blind CAM trials and replayable jobs](docs/trials/channel-trials.md)

- `crates/chipwise-feeds/`: pure Rust calculations and the `chipwise-feeds-native` JSONL executable.
- `mymill_feeds/`: profiles, catalog tools, calculator adapters and command-line interfaces.
- `docs/feeds/` and `tests/`: calculation contracts and source/headless validation with frozen offline fixtures.
- `cam/`: the native STEP-to-CAM app's web workbench, samples, tools and dependency pins.
- `crates/chipwise-cam/`, `crates/chipwise-post/`, and `crates/chipwise-cam-server/`: STEP job authoring, canonical toolpaths and TCP posting, and the local server and CLI.

The earlier browser/WASM CAM and GPU prototypes are preserved in Git history.

## Local STEP CAM

Build with the project Nix shell, which supplies Rust 1.98.1 and Python. On a system without Nix, use Python 3.12+, Rust 1.98.1 or newer, Git, and a system linker. The dependency bootstrap verifies and patches the pinned STEP import dependencies. The workbench and its three.js dependency are embedded in the binary.

```sh
nix develop -c python cam/scripts/fetch_camlib.py
nix develop -c cargo build --release -p chipwise-cam-server
target/release/chipwise-cam serve --host 127.0.0.1 --port 8737 --workspace ./jobs
```

Open `http://127.0.0.1:8737`, or add `--open` on a desktop. A new STEP opens as a blank job. Pick a machine, create a setup and define the stock, workholding and work zero. Add a toolpath, select its geometry where required and choose a cutter. The operation copies the cutter’s **Default** recipe. Edit the values in the operation, or click **Calculate…** to preview cutting data for the selected tool, machine and material. Review the values before use. Changing the shop recipe affects future selections.

**Inspect stock** pauses planned playback and opens a local section near the tool. Click the part or enter setup coordinates, choose XY, XZ or YZ, then zoom or edit the width. Drag a ruler across the section to estimate a distance. Amber shows material outside the model. The displayed grid spacing is the local replay resolution. Moving or zooming the window leaves the job’s stock accuracy unchanged. [Local inspection](docs/kernel.md#local-stock-inspection) supports round bars and setup-aligned boxes. Flips and side setups require aligned axes and all earlier playbacks.

Select a toolpath under **Removed by** to see what it cut. Green shows its removal in this section up to the playhead. **Here** estimates that area in mm². **Total** estimates the volume for the entire toolpath in mm³ using the job grid, including later moves.

The CLI accepts the saved workbench job payload as well as standalone native job JSON. `chipwise-cam post` replays each setup program and makes the same release decision as the workbench: a finding that blocks export there, including an unaccepted reviewable one, stops the CLI with the same reasons.

```sh
target/release/chipwise-cam plan cam/samples/bracket.step --out bracket-plan.json
```

The default job uses 6061 aluminum and the generic LinuxCNC mill profile. Pass `--job FILE` to use a saved job JSON file. See the [API and job model](cam/API.md) and the [postprocessor extension guide](crates/chipwise-post/README.md).

The pinned `specify-core` runs in process with its CLI disabled. Its upstream geometry kernel scales lengths to millimetres. The carried unit qualification patches require explicit supported, uniform STEP units before geometry import so omitted or conflicting units cannot silently be interpreted as millimetres.

Circle-segment finishing uses the native [cutter profiles](crates/chipwise-cutter/README.md),
[curvature-matched axis policy](crates/chipwise-camcore/README.md) and optional
[contact-diameter feeds](crates/chipwise-camcore/FEEDS.md#use-the-actual-contact-diameter).

The workbench records plan outcomes, polling stalls, playback seeks and export activity in versioned JSON Lines. With `--workspace ./jobs`, each job writes to `./jobs/<job-id>/events.jsonl`. Set `--event-log-dir DIR` or `CHIPWISE_CAM_EVENT_LOG_DIR` to choose another root. Use `off` to disable logging. [Event schema and limits](cam/API.md#diagnostic-event-log)

## Examples and local commands

The [indexed slicer client](crates/chipwise/examples/slicer_client.rs) plans a pocket in two setups on two machine profiles. It changes the facing direction and the side index independently, then compares each revision with a fresh plan, verification and posted output.

[Compare benchmark results](docs/benchmarks.md) across roughing, finishing and interactive edits with matched inputs and explicit quality checks.

[Finishing experiments](crates/chipwise/examples/saddle/README.md) compare search rules on recorded candidate measurements and check promising rules against live CAM planning.

Use the project Nix shell. Standalone Cargo commands in a fresh checkout require the native CAM source bootstrap.

```sh
nix develop -c scripts/check.sh
# Focused checks:
nix develop -c python cam/scripts/fetch_camlib.py
nix develop -c cargo build --locked --release -p chipwise-feeds --bin chipwise-feeds-native
nix develop -c python -m pytest -q
nix run .#chipwise-agent -- list-profiles
```

The full check command prepares the pinned CAM dependencies, builds the native calculator, runs Rust, Python and workbench tests, checks the frozen feeds fixtures, and builds/verifies the Python distribution inputs.

Source checks do not establish toolpath acceptance or physical machining validation.

## Local machine configuration

Machine-specific files remain in an external configuration checkout:

```sh
export FUSION_CAM_CONFIG_ROOT=/Users/gardnervickers/src/github.com/gardnervickers/mymill
nix run .#chipwise-agent -- list-tools
```

That root owns machine profiles, calibration, live tool catalogs, `mymill.ini` and `tool.tbl`. External profiles override built-ins by name. Keep only intended overrides there; a copied built-in profile hides later built-in corrections. Without a configured root, portable profiles remain available and the bundled tool catalog is empty. No sibling checkout is guessed. The catalog editor writes only to the selected configuration root. Frozen test fixtures never read live controller files.

The [Rust calculator](crates/chipwise-feeds) owns the cutting equations, search and calibration. Python provides catalog access, command-line and UI adapters. The Nix applications include the matching native executable. In a source checkout, build the release executable as shown above. The adapter looks under `$CARGO_TARGET_DIR/release` or `target/release`. For a Python wheel, set `FUSION_CAM_FEEDS_NATIVE` to the executable built from the same sources. The adapter verifies the source fingerprint and rejects stale binaries or a request for the retired Python backend.

See [commanded-cut evaluation and scheduling design](docs/feeds/command-evaluator.md) for the boundary between an operation recommendation, an edited command and a stock-aware schedule.

## Compatibility

The public commands remain `chipwise`, `chipwise-agent`, `chipwise-recipes` and `chipwise-tui`, with the original `mymill-*` aliases. Python `mymill_feeds` imports and saved tool metadata remain compatible. Select local machine and tool configuration with `FUSION_CAM_CONFIG_ROOT`.

## Preserved work

The main history contains two WIP source checkpoints before this refocus:

- `c6e716a7797ca0492515eae94162be40bd3d4281`: the original local browser/GPU source, historical Fusion policy work, example geometry and unique source variants from twelve managed worker checkouts.
- `4747d6ae66e814db878e84228a884b66c40d8fd6`: the coherent later browser source, merged with published main `8b517f052b5b1188afd4f25f822bb5493ed3486c`. Its `archive/checkpoint-inventory.json` records source hashes, executable flags and reconstruction references for the worker variants.

These are preservation checkpoints with full-suite validation pending at capture. Generated bundles, downloaded vendor dependencies, credentials, runtime configuration and native caches are excluded. The active scope commit follows these checkpoints on `main`.
