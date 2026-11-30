# Chipwise

Chipwise provides a native Rust feeds-and-speeds backend, Fusion CAM add-ins and the native STEP-to-CAM app under `cam/`. The STEP app serves a local web workbench and uses pluggable posts. GPU simulation and browser/WASM CAM remain outside the active scope unless explicitly requested. Historical source is preserved in the main checkpoints named in README.md.

## Development

- Use the project Nix flake/development shell for dependencies. Run the complete source suite with `nix develop -c scripts/check.sh`; individual Python checks use `nix develop -c python -m pytest -q`.
- The designated reviewer runs the full suite once per frozen candidate. Workers use `nix develop -c scripts/check.sh --fast` and focused tests. See [CAM acceptance metrics](cam/acceptance/metrics/README.md).
- Work lands on `main` through the [integration lane](docs/integration.md): push a side branch and report it ready; the integrator merges ready branches with `scripts/integrate.sh`.
- The native calculator lives in `crates/chipwise-feeds/`. Python profile/catalog interfaces and compatible calculation APIs live in `mymill_feeds/`; Fusion adapters live in `fusion_addins/`. Keep calculation code free of Fusion APIs.
- Python import names, public command aliases and Fusion add-in IDs remain stable for compatibility. Configured Fusion calculations must fail visibly if the selected native backend is missing or incompatible.
- For gardnervickers repositories use `robo-git` for commits/network operations and `robo-gh` for GitHub APIs. If provisioning is unavailable, report `robo-github-setup` / `sync-robo-github-token`; do not use human credentials, read credential files or change managed authentication.
- For a local Git worktree use `nix develop` or an explicit `git+file://` reference; avoid `path:.` copies of ignored build output.

## External state and validation

Machine configuration, calibration and live tool catalogs belong to the external checkout selected with `FUSION_CAM_CONFIG_ROOT`. Never deploy or edit LinuxCNC runtime files during ordinary utility work. Test fixtures are frozen examples, not live machine configuration.

Preserve ignored runtime.json, native caches, local build output and unrelated dirty state. Running the installer changes Fusion runtime configuration and add-in registration; source cleanup and tests do not authorize installation or deployment.

Coordinate edits between engine and Fusion owners. Source/headless checks do not establish live Fusion Apply/Cancel behavior, generated toolpath acceptance or physical machining validation.
